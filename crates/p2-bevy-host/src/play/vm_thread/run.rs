use p2_math::Rotator;
use p2_unreal::{PlayerView, classes};
use super::*;

impl Simulation {
    pub(in crate::play) fn run(&mut self, mut job: Job) -> VmFrame {
        let mut frame = std::mem::take(&mut job.frame).recycle(job.batch.step);
        let playing = job.playing && self.player.is_some();
        self.vm.options.player_physics = playing;
        self.diagnostics.set_vm_profile(&mut self.vm, job.vm_profile);
        let started = Instant::now();
        for &MovieStatus { movie, plays, width, height, playing } in &job.movie_status {
            self.vm.set_movie_status(movie, plays, width, height, playing);
        }
        self.sync_emitter_reports(&mut job, &mut frame);
        if job.toggle_fullscreen {
            self.vm.toggle_fullscreen();
        }
        if playing && let Err(error) = job.key_events.iter().try_for_each(|event| {
            self.vm.mouse_input(event.motion_before)?;
            self.vm.key_event(event.key, event.change)
        }).and_then(|()| self.vm.player_input(&job.held, job.mouse)) {
            bevy::log::warn!("input: {error}");
        }
        frame.part("vm input", started);
        frame.steps = 1;
        let mut photo = self.simulate_step(&mut job, &mut frame);
        while frame.steps < job.batch.count && !self.vm.level_change_requested() {
            frame.steps += 1;
            photo = self.simulate_step(&mut job, &mut frame);
        }
        frame.step = frame.steps as f32 * job.batch.step;
        if job.vm_profile == VmProfile::TickByClass && self.diagnostics.census_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
            self.diagnostics.census_at = Some(Instant::now());
            self.diagnostics.log_census(&mut self.vm);
        }
        let started = Instant::now();
        for &(actor, BoneFrame { location, axes }) in &job.placed {
            self.vm.place_attachment(actor, location, axes.map(Into::into));
        }
        frame.part("vm attachments", started);
        let started = Instant::now();
        self.begin_reads(photo);
        let followed = &job.followed;
        let mut recent = std::mem::take(&mut self.recent_read);
        recent.clear();
        recent.extend(self.recent.iter().flatten().copied().filter(|actor| !followed.contains(actor)));
        self.prepare_actor_batch(&mut frame);
        let before = self.diagnostics.reads;
        let scan = Instant::now();
        for &actor in followed.iter().chain(&recent) {
            self.pass_actor(actor, &mut frame);
        }
        let elapsed = started.elapsed();
        if elapsed.as_millis() >= 4 && self.diagnostics.slow_read_at.is_none_or(|last| last.elapsed().as_secs() >= 1) {
            self.diagnostics.slow_read_at = Some(started);
            let [cached, refreshed, dynamic] = std::array::from_fn(|i| self.diagnostics.reads[i] - before[i]);
            bevy::log::info!(
                "slow VM actor reads: {:.2?} total, {:.2?} setup, {} followed, {} recent, {} writes, {cached} cached, {refreshed} refreshed, {dynamic} dynamic, {} changed",
                elapsed, scan.duration_since(started), followed.len(), recent.len(), self.actors.quiet.written.len(), frame.actor_changes.len()
            );
        }
        frame.part("vm read actors", started);
        let started = Instant::now();
        for &actor in followed {
            if job.visible.contains(&actor) || job.casting.contains(&actor) || !self.poses.posed.contains(&actor) {
                self.read_pose(actor, &mut frame);
            }
        }
        for &actor in &recent {
            self.read_pose(actor, &mut frame);
        }
        self.recent_read = recent;
        frame.part("vm read poses", started);
        self.vm.set_video_modes(p2_host::window::video_modes());
        if let Some([x, y]) = job.cursor {
            self.vm.set_mouse_position(x, y);
        }
        frame.hud.pointer = self.vm.pointer();
        if !job.typed.is_empty()
            && let Err(error) = self.vm.typed(&job.typed)
        {
            bevy::log::warn!("typed: {error}");
        }
        frame.kept.travel = self
            .vm
            .take_commands(|command| matches!(command, HostCommand::Travel(_)))
            .filter_map(|command| if let HostCommand::Travel(url) = command { Some(url) } else { None })
            .last();
        let started = Instant::now();
        self.draw_hud(&mut frame, job.canvas);
        frame.part("hud scripts", started);
        self.vm.set_stat_time(p2_unreal::StatTime::Actor, self.diagnostics.last_tick);
        self.vm.set_stat_time(p2_unreal::StatTime::Hud, started.elapsed());
        let started = Instant::now();
        self.read_after_hud(&mut frame, &job.watched, &job.sounding, photo);
        self.particles.read_beam_ends(&mut self.vm, &mut frame.particles, &frame.kept.spawned);
        frame.part("vm read after hud", started);
        self.finish_profile(&mut frame);
        frame.job_buffers = JobBuffers { held: job.held, followed: job.followed, visible: job.visible, casting: job.casting, placed: job.placed, watched: job.watched, sounding: job.sounding };
        frame.diagnostics.timing = playing.then(|| ReportTiming { first_input: job.first_input, submitted: job.submitted, finished: Instant::now() });
        frame
    }

    fn simulate_step(&mut self, job: &mut Job, frame: &mut VmFrame) -> photo::PhotoMode {
        let started = Instant::now();
        let errors = self.vm.tick_level(job.batch.step);
        self.diagnostics.last_tick = started.elapsed();
        frame.part("vm tick", started);
        for (actor, error) in errors.iter().take(3) {
            bevy::log::warn!("{actor}: {error}");
        }
        for line in self.vm.diagnostics.log.drain(..) {
            if !self.diagnostics.logged.contains(&line) {
                bevy::log::info!("vm: {line}");
                self.diagnostics.logged.insert(line);
            }
        }
        let started = Instant::now();
        if job.playing {
            match self.vm.player_view() {
                Ok(view) => {
                    self.view = view;
                    frame.view = view;
                    frame.unshaken = view.and_then(|view| self.unshaken_rotation(&view));
                }
                Err(error) => bevy::log::warn!("view: {error}"),
            }
        }
        self.take_audio_commands(frame);
        let photo = photo::PhotoMode::read(&mut self.vm);
        if !photo.active {
            self.refresh_render_marks(job);
        }
        for &actor in job.visible.iter().chain(&self.render_marks.marked).filter(|_| !photo.active) {
            if let Err(error) = self.vm.mark_rendered(actor) {
                bevy::log::warn!("{actor:?}: {error}");
            }
        }
        frame.part("vm view", started);
        photo
    }

    fn unshaken_rotation(&self, view: &PlayerView) -> Option<Rotator> {
        if view.behind || view.interpolating || view.cutscene {
            return None;
        }
        let store = &self.vm.store;
        let player = self.vm.player()?;
        if let Some(viewport) = self.vm.viewport()
            && store.read_or(viewport, classes::Player::Actor, None) != Some(player)
        {
            return None;
        }
        if view.actor? != store.read_or(player, classes::Controller::Pawn, None)? {
            return None;
        }
        let rotation = store.rotation(player);
        let matches_view = |turn: Rotator| (0..3).all(|axis| shortest_turn(turn[axis], view.rotation[axis]) == 0);
        (matches_view(rotation) || matches_view(rotation + store.rotator_of(player, classes::PlayerController::ShakeRot))).then_some(rotation)
    }

    fn finish_profile(&mut self, frame: &mut VmFrame) {
        frame.diagnostics.profile = self.vm.diagnostics.tick_profile.take().unwrap_or_default();
        let vm_time = frame.diagnostics.times.iter().filter(|(name, _)| !name.contains(": ")).map(|(_, time)| *time).sum();
        let functions = self.vm.take_function_profile();
        self.trace_frame(&functions);
        self.diagnostics.log_work(&mut self.vm, vm_time, functions);
    }

    fn sync_emitter_reports(&mut self, job: &mut Job, frame: &mut VmFrame) {
        let report_start = Instant::now();
        frame.particles.retired_reports = self.vm.replace_emitter_reports(std::mem::take(&mut job.emitter_reports));
        frame.part("vm tick: emitter reports", report_start);
    }

    fn take_audio_commands(&mut self, frame: &mut VmFrame) {
        let commands: Vec<_> = self.vm.take_commands(|command| matches!(command, HostCommand::Sound(_) | HostCommand::Music(_) | HostCommand::StopSounds(_))).collect();
        for command in commands {
            match command {
                HostCommand::Sound(played) => {
                    let position = played.location.or_else(|| played.actor.map(|actor| self.vm.store.location(actor)));
                    frame.audio.commands.push(AudioCommand::Sound(played, position));
                }
                HostCommand::Music(command) => {
                    let (actor, song) = match &command {
                        MusicCommand::Play { actor, song, radius, .. } => {
                            if *radius == 0.0 {
                                self.audio.deferred_song = None;
                            }
                            (*actor, self.vm.open_song(song))
                        }
                        MusicCommand::Defer { song } => {
                            self.audio.deferred_song.clone_from(song);
                            (None, None)
                        }
                        MusicCommand::SetVolume { volume } if *volume > 0.0 => {
                            (None, self.audio.deferred_song.take().and_then(|song| self.vm.open_song(&song)))
                        }
                        _ => (None, None),
                    };
                    frame.audio.commands.push(AudioCommand::Music(command, actor.map(|actor| self.vm.store.location(actor)), song));
                }
                HostCommand::StopSounds(stop) => {
                    if stop == p2_unreal::SoundStop::All {
                        self.audio.deferred_song = None;
                    }
                    frame.audio.commands.retain(|command| !command.stopped_by(stop));
                    frame.audio.sound_stop = frame.audio.sound_stop.max(Some(stop));
                }
                _ => {}
            }
        }
    }

    pub(super) fn read_pose(&mut self, actor: ObjectId, frame: &mut VmFrame) {
        let pose = self.vm.pose_sample(actor).map(|sample| self.actor_pose(sample));
        frame.poses.insert(actor, pose);
        if let Some(bones) = self.vm.ragdoll_pose(actor) {
            frame.ragdolls.insert(actor, bones);
        }
        self.poses.posed.insert(actor);
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/run.rs"]
mod tests;
