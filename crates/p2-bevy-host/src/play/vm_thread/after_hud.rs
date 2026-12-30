use super::*;
use p2_unreal::classes;

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/after_hud.rs"]
mod tests;

impl Simulation {
    pub(in crate::play) fn read_after_hud(&mut self, frame: &mut VmFrame, watched: &[ObjectId], sounding: &[ObjectId], photo: photo::PhotoMode) {
        let mut started = Instant::now();
        let mut part = |frame: &mut VmFrame, name: &'static str| frame.part(name, std::mem::replace(&mut started, Instant::now()));
        self.begin_reads(photo);
        self.read_hud_actors(frame);
        let new: Vec<ObjectId> = self.vm.object_ids().skip(self.seen).collect();
        self.seen += new.len();
        self.read_spawned(frame, &new);
        part(frame, "after hud: hud actors and spawned");
        self.prepare_actor_batch(frame);
        for index in 0..self.hud.drawn.len() {
            let actor = self.hud.drawn[index];
            self.pass_actor(actor, frame);
        }
        for &actor in watched.iter().chain(&new) {
            self.pass_actor(actor, frame);
        }
        part(frame, "after hud: watched actors");
        self.update_tracked_lists(frame, &new);
        self.lights.animate(&self.vm, &mut frame.lights);
        self.lights.read_glows(&self.vm, &mut frame.lights);
        part(frame, "after hud: lights, switches, coronas");
        self.recent.swap(0, 1);
        self.recent[0] = new;
        self.take_host_commands(frame);
        part(frame, "after hud: host commands");
        let written = self.vm.take_changed_emitter_settings();
        let vm = &self.vm;
        frame.particles.emitter_changes = self.particles.emitter_values.changes(vm, watched, self.actors.mark);
        frame.particles.emitter_settings.extend(written.into_iter().filter(|&actor| !vm.store.is_deleted(actor)).map(|actor| (actor, crate::actors::emitter_settings(vm, actor))));
        part(frame, "after hud: emitter changes");
        for &actor in watched.iter().filter(|&&actor| vm.store.read_or(actor, classes::Emitter::ActorForcesEnabled, false)) {
            frame.particles.forces.push((actor, vm.emitter_pushes(actor).map(|(location, velocity, radius, scale)| ActorForce { location, velocity, radius, scale }).collect()));
        }
        self.level_lines.read(&mut self.vm, &self.recent[0], watched, &mut frame.particles);
        part(frame, "after hud: actor forces and level lines");
        frame.render.show_flags = self.vm.viewer_show_flags();
        frame.render.render_mode = self.vm.viewer_render_mode();
        frame.render.screen = self.vm.player().map(|player| self.vm.screen_effects(player));
        let vm = &self.vm;
        frame.render.movies.extend(vm.movie_textures().filter_map(|(texture, movie)| Some((vm.store.object(texture).path.clone(), movie, vm.movie(movie)?.clone()))));
        frame.paused = vm.paused();
        frame.level_time = level_time(vm);
        frame.time_dilation = vm.time_dilation();
        frame.quit = self.quit;
        self.read_audio(frame, sounding);
        for index in 0..self.audio.trace_actors.len() {
            self.pass_actor(self.audio.trace_actors[index], frame);
        }
        self.read_settings(frame);
        self.scene.read_zone_fogs(&self.vm, frame);
        self.scene.read_scene_links(&self.vm, self.view, frame);
        frame.scene.volume_fog = self.volume_fog();
    }

    fn volume_fog(&self) -> Option<p2_render::world::scene::ZoneFog> {
        let vm = &self.vm;
        let target = self.view?.actor?;
        let volume = vm.store.read_or(target, if vm.store.is_a(target, Kind::Pawn) { classes::Pawn::HeadVolume } else { classes::Actor::PhysicsVolume }, None)?;
        crate::actors::zone_fog(vm, volume)
    }

    fn read_hud_actors(&mut self, frame: &mut VmFrame) {
        self.hud.drawn.clear();
        for item in frame.hud.items.iter() {
            if let CanvasItem::Actor { actor, .. } = item && !self.hud.drawn.contains(actor) {
                self.hud.drawn.push(*actor);
            }
        }
        for index in 0..self.hud.drawn.len() {
            self.read_pose(self.hud.drawn[index], frame);
        }
    }

    pub(super) fn canvas_draws(&mut self, samples: Vec<p2_unreal::CanvasActorSample>) -> CanvasDraws {
        let mut roots = FxHashMap::default();
        let mut children = FxHashMap::default();
        for sample in samples.iter().filter(|sample| sample.parent.is_none()) {
            *children.entry(sample.actor).or_insert(0) += 1;
        }
        let mut keys = Vec::with_capacity(samples.len());
        let mut draws = CanvasDraws::default();
        self.hud.models.retain(|_, model| Arc::strong_count(model) > 1);
        self.hud.sprite_textures.retain(|_, path| Arc::strong_count(path) > 1);
        for sample in samples {
            let actor = sample.actor;
            // Direct calls keep their command ordinals even when the actor also appears on a bone.
            let counts = if sample.parent.is_some() { &mut children } else { &mut roots };
            let count = counts.entry(actor).or_insert(0);
            let key = (actor, *count);
            *count += 1;
            keys.push(key);
            let (root, location, rotation) = if let Some(parent) = &sample.parent {
                let Some(&base) = keys.get(parent.index) else { continue };
                let Some(draw) = draws.get_mut(&base) else { continue };
                let attachment = BoneAttachment {
                    base: base.0,
                    bone: self.lower_name(parent.bone),
                    bone_id: parent.bone,
                    relative_location: parent.relative_location,
                    relative_rotation: parent.relative_rotation,
                };
                draw.children.push(CanvasChild { key, scale: sample.scale, attachment });
                (Some(draw.root.unwrap_or(base)), draw.place.location, draw.place.rotation)
            } else {
                (None, sample.location, sample.rotation)
            };
            let place = p2_render::lighting::actor_light::ActorPlace { location, rotation, glow: sample.glow };
            let model = sample.model.map(|look| {
                let vm = &self.vm;
                Arc::clone(self.hud.models.entry(look).or_insert_with_key(|look| Arc::new(CanvasMesh {
                    path: vm.store.object(look.mesh).path.clone(),
                    static_mesh: look.static_mesh,
                    unlit: look.unlit,
                    skins: look.skins.iter().map(|skin| skin.map(|skin| crate::actors::skin_material(vm, skin))).collect(),
                })))
            });
            let effect = sample.effect.map(|effect| match effect {
                p2_unreal::CanvasEffect::Sprite { texture, style } => {
                    let path = self.hud.sprite_textures.entry(texture).or_insert_with(|| Arc::from(self.vm.store.object(texture).path.as_str()));
                    CanvasEffect::Sprite { texture: Arc::clone(path), style }
                }
                p2_unreal::CanvasEffect::Particle { shown } => CanvasEffect::Particle { shown },
            });
            let pose = sample.pose.map(|pose| Box::new(self.actor_pose(*pose)));
            draws.insert(key, CanvasDraw { root, children: Vec::new(), place, model, effect, pre_pivot: sample.pre_pivot, pose, ragdoll: sample.ragdoll });
        }
        draws
    }

    fn read_spawned(&mut self, frame: &mut VmFrame, new: &[ObjectId]) {
        for &actor in new {
            let vm = &self.vm;
            let Some(class) = vm.store.object(actor).class else { continue };
            if vm.store.is_a(actor, Kind::Emitter)
                && !vm.store.is_deleted(actor)
                && crate::actors::emitter_objects(vm, actor).is_empty()
                && matches!(vm.store.default_value(class, classes::Emitter::Emitters), Some(p2_unreal::Value::Array(items)) if !items.is_empty())
            {
                let class = vm.store.name(vm.store.class(class).name).to_owned();
                if self.particles.emitterless.insert(class.clone()) {
                    bevy::log::warn!("spawned {class} ({actor:?}) has no particle emitter to simulate though its class declares some: Emitters {:?}", vm.store.get(actor, classes::Emitter::Emitters));
                }
            }
        }
        frame.kept.spawned.extend(
            new.iter()
                .filter(|&&actor| self.vm.store.is_a(actor, Kind::Actor))
                .map(|&actor| Spawned {
                    actor,
                    mesh: mesh_actor(&self.vm, actor),
                    skeletal: skeletal_actor(&self.vm, actor),
                    emitter: emitter_actor(&self.vm, actor),
                    sprite: crate::actors::sprite_actor(&self.vm, actor),
                    corona: crate::actors::corona_actor(&self.vm, actor),
                    restyled: false,
                })
                .filter(|s| s.mesh.is_some() || s.skeletal.is_some() || s.emitter.is_some() || s.sprite.is_some() || s.corona.is_some())
                .inspect(|s| {
                    if s.corona.is_some() {
                        self.lights.corona_quads.insert(s.actor);
                    }
                }),
        );
    }

    fn update_tracked_lists(&mut self, frame: &mut VmFrame, new: &[ObjectId]) {
        let vm = &self.vm;
        self.lights.update_lists(vm, new);
        self.audio.update_volumes(vm, new);
        self.particles.update_fluids(vm, new, &mut frame.particles);
        self.scene.pass_switches(vm, frame);
        self.lights.show_coronas(&mut self.vm, self.view, frame);
    }

    fn take_host_commands(&mut self, frame: &mut VmFrame) {
        let commands: Vec<_> = self
            .vm
            .take_commands(|command| {
                matches!(
                    command,
                    HostCommand::Projector(_)
                        | HostCommand::Particle(_)
                        | HostCommand::Window(_)
                        | HostCommand::Quit
                        | HostCommand::SetMouse(_)
                        | HostCommand::SaveGame { .. }
                        | HostCommand::OpenUrl(_)
                        | HostCommand::Screenshot
                )
            })
            .collect();
        frame.particles.plings.append(&mut self.vm.actor_fx.plings);
        let edited = std::mem::take(&mut self.vm.actor_fx.fluid_inits);
        frame.particles.fluid_inits.extend(edited.into_iter().filter_map(|surface| crate::actors::fluid_actor(&self.vm, surface, surface.0 + 1)));
        frame.render.shot = self.vm.actor_fx.player_flash.take().filter(|&weapon| !self.vm.store.is_deleted(weapon)).map(|weapon| {
            let turn = self.vm.store.vector(weapon, classes::Weapon::ShakeRotMag).x.abs();
            let push = self.vm.store.vector(weapon, classes::Weapon::ShakeOffsetMag).x.abs();
            (weapon, turn.max(push * 20.0))
        });
        frame.render.person_hits.append(&mut self.vm.actor_fx.person_hits);
        frame.render.heads_lost.append(&mut self.vm.actor_fx.heads_lost);
        frame.render.severed_limbs.extend(self.vm.severed_limbs());
        frame.render.fluid_hits.append(&mut self.vm.actor_fx.fluid_hits);
        frame.render.projector_actors = self.vm.projector_actors();
        let vm = &self.vm;
        for command in commands {
            match command {
                HostCommand::Projector(event) => frame.render.projections.push(match event {
                    ProjectorEvent::Attach(actor) => (event, projector_actor(vm, actor)),
                    ProjectorEvent::Detach(_) | ProjectorEvent::Abandon(..) => (event, None),
                }),
                HostCommand::Particle(command) => frame.particles.commands.push(command.with_properties(|emitter| emitter_properties(vm, emitter))),
                HostCommand::Window(request) => frame.kept.window = Some(request),
                HostCommand::Quit => self.quit = true,
                HostCommand::SetMouse([x, y]) => frame.kept.set_mouse = Some([x as f32, y as f32]),
                HostCommand::SaveGame { slot, dir, save } => crate::saves::write(slot, dir, save),
                HostCommand::OpenUrl(url) => open_url(&url),
                HostCommand::Screenshot => frame.kept.screenshot = true,
                _ => {}
            }
        }
    }

    fn read_settings(&mut self, frame: &mut VmFrame) {
        let changed = keep_changed_configs(&mut self.vm);
        if changed || !std::mem::replace(&mut self.settings_sent, true) {
            let vm = &mut self.vm;
            frame.kept.settings = Some(p2_host::settings::Settings::read(|query| vm.get_command(query)));
        }
    }
}

pub(crate) fn keep_changed_configs(vm: &mut Vm<Arc<Loader>>) -> bool {
    let changed = vm.take_changed_configs();
    for config in &changed {
        if let Some(copy) = &config.copy {
            p2_host::settings::write_ini(copy, &config.text);
        }
        if config.file == Some(p2_unreal::ConfigFile::System)
            && let Some(data) = p2_host::game_dir::user_data()
        {
            let machine = p2_host::settings::machine_sections(|key| vm.config_value(p2_unreal::ConfigFile::System, p2_host::window::ENGINE_SECTION, key));
            p2_host::settings::share_machine_keys(&data, &config.written, &machine);
        }
    }
    !changed.is_empty()
}

fn open_url(url: &str) {
    let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Err(error) = std::process::Command::new(opener).arg(url).spawn() {
        bevy::log::warn!("opening {url}: {error}");
    }
}
