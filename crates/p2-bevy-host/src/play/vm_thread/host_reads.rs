use super::*;
use p2_unreal::classes;

impl Simulation {
    pub(in crate::play) fn begin_reads(&mut self, photo: photo::PhotoMode) {
        let since = self.actors.mark;
        self.actors.mark = self.vm.store.stamp();
        self.vm.store.next_stamp();
        self.actors.quiet.wake(&mut self.vm.store, since);
        self.lights.written.extend_from_slice(&self.actors.quiet.written);
        self.level_lines.written.extend_from_slice(&self.actors.quiet.written);
        self.set_read_dilation(self.vm.time_dilation().to_bits());
        self.actors.cull_volume = self.vm.set_cull_view(self.view.and_then(|view| view.actor));
        let hidden_pawn = photo.hidden_pawn(&self.vm);
        self.actors.view_key = ViewKey { viewed: self.view.and_then(|view| view.actor), behind: self.view.is_some_and(|view| view.behind), hidden_pawn, ..self.actors.view_key };
    }

    fn set_read_dilation(&mut self, dilation: u32) {
        if self.actors.time_dilation == 1.0f32.to_bits() && dilation != self.actors.time_dilation {
            // At normal speed ownership cannot affect particle time.
            let sent = &self.actors.sent;
            self.actors.quiet.actors.retain(|id| sent.get(id).is_some_and(|s| s.frame.emitters_disabled.is_empty()));
        }
        self.actors.time_dilation = dilation;
    }

    // HUD scripts can write objects between batches. Within a batch pass_actor only reads the VM.
    pub(super) fn prepare_actor_batch(&mut self) {
        let actors = &mut self.actors;
        actors.quiet.notice(&self.vm.store, actors.mark);
        let key = (actors.view_key, actors.cull_volume);
        if actors.quiet.key != key {
            actors.quiet.key = key;
            actors.quiet.actors.clear();
        }
    }

    pub(super) fn pass_actor(&mut self, actor: ObjectId, frame: &mut VmFrame) {
        let actors = &mut self.actors;
        if actors.quiet.actors.contains(&actor) {
            self.diagnostics.reads[0] += 1;
            return;
        }
        let (vm, store) = (&self.vm, &self.vm.store);
        let (time_dilation, view_key, cull_volume, mark) = (actors.time_dilation, actors.view_key, actors.cull_volume, actors.mark);
        let distance_limited = store.read_or(actor, classes::Actor::CullDistance, 0.0) != 0.0;
        let beyond = distance_limited && vm.beyond_cull_distance(actor, view_key.viewed);
        let particle_scale = || if time_dilation == 1.0f32.to_bits() { 1.0 } else { vm.particle_time_scale(actor) };
        let undrawn = |sent: &Sent| {
            (sent.steady || sent.view == view_key)
                && sent.view.hidden_pawn == view_key.hidden_pawn
                && sent.cull_volume == cull_volume
                && (!distance_limited || beyond == sent.beyond)
                && (sent.frame.emitters_disabled.is_empty() || particle_scale() == sent.frame.time_scale)
                && store.object(actor).drawn() <= sent.read_at
                && sent.others.iter().all(|&other| store.object(other).drawn() <= sent.read_at)
        };
        let quiet = |steady: bool, disabled: &[bool]| steady && !distance_limited && (disabled.is_empty() || time_dilation == 1.0f32.to_bits());
        let sent = actors.sent.get_mut(&actor);
        if sent.as_deref().is_some_and(undrawn) {
            self.diagnostics.reads[0] += 1;
            if let Some(sent) = sent {
                if store.object(actor).written() > sent.read_at {
                    sent.read_at = mark;
                    mirror_native_words(vm, &mut actors.mirrored, actor, frame);
                }
                if quiet(sent.steady, &sent.frame.emitters_disabled) {
                    actors.quiet.actors.insert(actor);
                }
            }
            return;
        }
        mirror_native_words(vm, &mut actors.mirrored, actor, frame);
        let always = sent.as_deref().is_some_and(|sent| !sent.steady);
        self.diagnostics.reads[if always { 2 } else { 1 }] += 1;
        if self.diagnostics.collect_reads_by_class
            && let Some(class) = store.object(actor).class
        {
            self.diagnostics.reads_by_class.entry(class).or_default()[usize::from(always)] += 1;
        }
        let (vm, view, hud_drawn, names) = (&self.vm, self.view.as_ref(), &self.hud.drawn, &mut self.poses.lower_names);
        let (owner_only, mut now) = vm.store.reading_drawn(|| {
            let owner_only = vm.store.read_or(actor, classes::Actor::bOwnerNoSee, false) || vm.store.read_or(actor, classes::Actor::bOnlyOwnerSee, false);
            let mut frame = actor_frame(vm, actor, view, hud_drawn, names);
            if view_key.hidden_pawn.is_some_and(|pawn| hangs_on(vm, actor, pawn)) {
                frame.seen = Seen::Nowhere;
            }
            (owner_only, frame)
        });
        now.vertex_mesh_gated = crate::actors::vertex_mesh_gated(vm, actor);
        if !now.emitters_disabled.is_empty() {
            now.time_scale = particle_scale();
        }
        let (read_at, steady) = (mark, now.attachment.is_none() && !owner_only);
        let vm = &self.vm;
        let others = || vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().chain(vm.store.objects_of(actor, classes::Actor::Skins).flatten()).chain((!steady).then(|| vm.view_chain(actor)).into_iter().flatten());
        if quiet(steady, &now.emitters_disabled) {
            actors.quiet.actors.insert(actor);
        }
        match sent {
            Some(sent) => {
                (sent.read_at, sent.steady, sent.view, sent.cull_volume, sent.beyond) = (read_at, steady, view_key, cull_volume, beyond);
                actors.quiet.keep_others(actor, &mut sent.others, others());
                if sent.frame == now {
                    return;
                }
                if sent.frame.look != now.look {
                    let vm = &self.vm;
                    let (mesh, skeletal, sprite) = vm.store.reading_drawn(|| (mesh_actor(vm, actor), skeletal_actor(vm, actor), crate::actors::sprite_actor(vm, actor)));
                    let corona = crate::actors::corona_actor(vm, actor);
                    if corona.is_some() {
                        self.lights.corona_quads.insert(actor);
                    } else {
                        self.lights.corona_quads.remove(&actor);
                    }
                    frame.kept.spawned.push(Spawned { actor, mesh, skeletal, emitter: None, sprite, corona, restyled: true });
                }
                sent.frame.clone_from(&now);
                frame.actor_changes.push((actor, now));
            }
            None => {
                let mut others_now = Vec::new();
                actors.quiet.keep_others(actor, &mut others_now, others());
                actors.sent.insert(actor, Sent { frame: now.clone(), read_at, steady, view: view_key, cull_volume, beyond, others: others_now });
                frame.actor_changes.push((actor, now));
            }
        }
    }

    pub(in crate::play) fn draw_hud(&mut self, frame: &mut VmFrame, canvas: HudCanvas) {
        if frame.kept.travel.is_none() {
            self.hud.kept = self.render_hud(canvas).into();
            self.hud.view = self.view;
        }
        frame.hud.items = Arc::clone(&self.hud.kept);
        frame.hud.view = self.hud.view;
    }

    pub(in crate::play) fn render_hud(&mut self, HudCanvas { size: [width, height], hud_inset, window_pixels, frame_seconds }: HudCanvas) -> Vec<CanvasItem> {
        if let Err(error) = self.vm.note_viewport(window_pixels) {
            bevy::log::warn!("ChangedResolution: {error}");
        }
        let Some(controller) = self.player else { return Vec::new() };
        self.vm.set_hud_inset(hud_inset);
        self.vm.set_frame_seconds(frame_seconds);
        self.vm.render_hud(controller, width, height).unwrap_or_else(|error| {
            bevy::log::warn!("HUD: {error}");
            Vec::new()
        })
    }

    pub(in crate::play) fn actor_mesh(&self, actor: ObjectId) -> Option<CanvasMesh> {
        let vm = &self.vm;
        let path = object_path(vm, actor, classes::Actor::Mesh)?;
        let skins = skin_materials(vm, actor);
        let scale = actor_scale(vm, actor);
        let follow = FollowActor { actor, scale, pre_pivot: vm.store.vector(actor, classes::Actor::PrePivot), skeletal: None };
        Some(CanvasMesh { path, skins, follow })
    }

    pub(in crate::play) fn actor_pose(&mut self, actor: ObjectId) -> Option<ActorPose> {
        self.vm.anim_channel(actor, 0)?;
        let vertex = self.vertex_channel(actor);
        let base = if vertex.is_some() { None } else { self.pose_of(actor, 0) };
        let mut blends = Vec::new();
        for index in 1.. {
            let Some((channel, _)) = self.vm.anim_channel(actor, index) else { break };
            let (alpha, bone) = (p2_assets::pose::channel_weight(channel.blend_alpha, channel.frame, channel.blend_in_time), channel.blend_bone);
            if alpha > 0.0
                && let Some(pose) = self.pose_of(actor, index)
            {
                blends.push((pose, alpha, self.lower_name(bone)));
            }
        }
        #[expect(clippy::needless_collect, reason = "`lower_name` needs `self` mutably while the list borrows the VM")]
        let scales: Vec<_> = self.vm.bone_scales(actor).collect();
        let scales = scales.into_iter().map(|(bone, scale)| (self.lower_name(bone), scale)).collect();
        #[expect(clippy::needless_collect, reason = "`lower_name` needs `self` mutably while the list borrows the VM")]
        let controls: Vec<_> = self.vm.bone_controls(actor).cloned().collect();
        let controls = controls.into_iter().map(|control| (self.lower_name(control.bone), control)).collect();
        let directions = self.vm.mesh_directions(actor).into_iter().map(|(bone, direction)| (self.lower_name(bone), direction)).collect();
        Some(ActorPose { base, blends, scales, controls, directions, root_pin: self.vm.root_pin(actor), vertex })
    }

    fn vertex_channel(&mut self, actor: ObjectId) -> Option<VertexChannel> {
        let (channel, animation) = self.vm.anim_channel(actor, 0)?;
        if animation.is_none() || animation != self.vm.store.read_or(actor, classes::Actor::Mesh, None) {
            return None;
        }
        let (sequence, fraction) = (channel.sequence, channel.frame.max(0.0));
        Some(VertexChannel { sequence: self.lower_name(sequence), fraction })
    }

    pub(in crate::play) fn lower_name(&mut self, name: p2_unreal::NameId) -> Arc<str> {
        let vm = &self.vm;
        let made = self.poses.lower_names.entry(name).or_insert_with(|| {
            if name == p2_unreal::NameId::NONE { Arc::from("") } else { Arc::from(vm.store.name(name).to_ascii_lowercase()) }
        });
        Arc::clone(made)
    }

    pub(in crate::play) fn pose_of(&mut self, actor: ObjectId, index: usize) -> Option<ChannelPose> {
        let (channel, animation) = self.vm.anim_channel(actor, index)?;
        let (sequence, frame, looping) = (channel.sequence, channel.frame.max(0.0), channel.looping);
        let tween = channel.tween().map(|(from, weight)| (Arc::clone(from), weight));
        let object = animation?;
        let vm = &mut self.vm;
        let animation = self
            .poses
            .animations
            .entry(object)
            .or_insert_with(|| {
                let path = vm.store.object(object).path.clone();
                PlayedAnimation::load(vm, object, &path)
            })
            .clone()?;
        let index = *self.poses.sequences.entry((object, sequence)).or_insert_with(|| animation.sequences.get(&self.vm.store.name(sequence).to_ascii_lowercase()).copied());
        let index = index?;
        let frames = animation.animation.sequences[index].num_frames.max(1) as f32;
        Some(ChannelPose { animation, sequence: index, time: frame * frames, looping, tween })
    }
}

impl Quiet {
    fn wake(&mut self, store: &mut p2_unreal::ObjectStore, since: u64) {
        let mut written = std::mem::take(&mut self.written);
        store.take_written(&mut written);
        self.stir(store, &written, since);
        self.written = written;
        self.peeked = 0;
    }

    fn notice(&mut self, store: &p2_unreal::ObjectStore, mark: u64) {
        let pending = store.written_since(self.peeked);
        self.peeked += pending.len();
        self.stir(store, pending, mark);
    }

    fn stir(&mut self, store: &p2_unreal::ObjectStore, objects: &[ObjectId], since: u64) {
        for &object in objects {
            self.actors.remove(&object);
            if store.object(object).drawn() > since
                && let Some(dependents) = self.dependents.get(&object)
            {
                for dependent in dependents {
                    self.actors.remove(dependent);
                }
            }
        }
    }

    fn keep_others(&mut self, actor: ObjectId, kept: &mut Vec<ObjectId>, now: impl Iterator<Item = ObjectId>) {
        self.others.clear();
        self.others.extend(now);
        if *kept == self.others {
            return;
        }
        for other in kept.iter() {
            if let Some(dependents) = self.dependents.get_mut(other)
                && let Some(at) = dependents.iter().position(|&dependent| dependent == actor)
            {
                dependents.swap_remove(at);
            }
        }
        for &other in &self.others {
            self.dependents.entry(other).or_default().push(actor);
        }
        std::mem::swap(kept, &mut self.others);
    }
}

fn mirror_native_words(vm: &Vm<Arc<Loader>>, mirrored: &mut FxHashMap<ObjectId, p2_unreal::native::NativeWords>, actor: ObjectId, frame: &mut VmFrame) {
    let kept = mirrored.get_mut(&actor);
    let Some(words) = vm.store.native_words(actor, kept.as_deref()) else { return };
    match kept {
        Some(kept) => kept.clone_from(&words),
        None => {
            mirrored.insert(actor, words.clone());
        }
    }
    frame.native_changes.push((actor, words));
}

fn hangs_on(vm: &Vm<Arc<Loader>>, actor: ObjectId, pawn: ObjectId) -> bool {
    actor == pawn || vm.store.read_or(actor, classes::Actor::Base, None) == Some(pawn) || vm.view_chain(actor).any(|other| other == pawn)
}

fn actor_frame(vm: &Vm<Arc<Loader>>, actor: ObjectId, view: Option<&p2_unreal::PlayerView>, hud_drawn: &[ObjectId], names: &mut FxHashMap<p2_unreal::NameId, Arc<str>>) -> ActorSnapshot {
    let (location, rotation) = location_rotation(vm, actor);
    let seen = if !vm.filtered_from_view(actor, view, p2_unreal::ViewScene::Main, hud_drawn) {
        Seen::Everywhere
    } else if vm.filtered_from_view(actor, view, p2_unreal::ViewScene::Child, hud_drawn) {
        Seen::Nowhere
    } else {
        Seen::InChildScenes
    };
    ActorSnapshot {
        location,
        rotation,
        time_scale: 1.0,
        gone: vm.store.is_deleted(actor),
        seen,
        attachment: bone_attachment(vm, actor, names),
        emitters_disabled: emitters_disabled(vm, actor),
        look: actor_look(vm, actor),
        glow: vm.store.read_or(crate::actors::lighting_actor(vm, actor), classes::Actor::AmbientGlow, 0u8),
        brush: vm.store.is_a(actor, Kind::Brush),
        vertex_mesh_gated: false,
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/host_reads.rs"]
mod tests;
