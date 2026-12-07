use super::*;
use p2_vm::classes;

impl Simulation {
    pub(in crate::play) fn begin_reads(&mut self, photo: photo::PhotoMode) {
        self.mark = self.vm.store.stamp();
        self.vm.store.next_stamp();
        self.time_dilation = self.vm.time_dilation().to_bits();
        self.cull_volume = self.vm.set_cull_view(self.view.and_then(|view| view.actor));
        let hidden_pawn = photo.hidden_pawn(&self.vm);
        self.view_key = ViewKey { viewed: self.view.and_then(|view| view.actor), behind: self.view.is_some_and(|view| view.behind), hidden_pawn, ..self.view_key };
    }

    pub(in crate::play) fn pass_actor(&mut self, actor: ObjectId, frame: &mut VmFrame) {
        let (vm, store) = (&self.vm, &self.vm.store);
        let (time_dilation, view_key, cull_volume) = (self.time_dilation, self.view_key, self.cull_volume);
        let undrawn = |sent: &Sent| {
            (sent.steady || sent.view == view_key)
                && sent.view.hidden_pawn == view_key.hidden_pawn
                && sent.time_dilation == time_dilation
                && sent.cull_volume == cull_volume
                && (store.read_or(actor, classes::Actor::CullDistance, 0.0) == 0.0 || vm.beyond_cull_distance(actor, view_key.viewed) == sent.beyond)
                && (sent.frame.emitters_disabled.is_empty() || vm.particle_time_scale(actor) == sent.frame.time_scale)
                && store.object(actor).drawn() <= sent.read_at
                && sent.others.iter().all(|&other| store.object(other).drawn() <= sent.read_at)
        };
        if self.sent.get(&actor).is_some_and(undrawn) {
            self.reads[0] += 1;
            if let Some(sent) = self.sent.get_mut(&actor).filter(|sent| store.object(actor).written() > sent.read_at) {
                sent.read_at = self.mark;
                if let Some(words) = store.native_words(actor, self.mirrored.get(&actor)) {
                    self.mirrored.insert(actor, words.clone());
                    frame.native_changes.push((actor, words));
                }
            }
            return;
        }
        if let Some(words) = self.vm.store.native_words(actor, self.mirrored.get(&actor)) {
            self.mirrored.insert(actor, words.clone());
            frame.native_changes.push((actor, words));
        }
        let always = self.sent.get(&actor).is_some_and(|sent| !sent.steady);
        self.reads[if always { 2 } else { 1 }] += 1;
        if self.vm.diagnostics.tick_profile.is_some()
            && let Some(class) = store.object(actor).class
        {
            self.reads_by_class.entry(class).or_default()[usize::from(always)] += 1;
        }
        let (vm, view, hud_drawn, names) = (&self.vm, self.view.as_ref(), &self.hud_drawn, &mut self.lower_names);
        let (owner_only, mut now) = vm.store.reading_drawn(|| {
            let owner_only = vm.store.read_or(actor, classes::Actor::bOwnerNoSee, false) || vm.store.read_or(actor, classes::Actor::bOnlyOwnerSee, false);
            let mut frame = actor_frame(vm, actor, view, hud_drawn, names);
            if view_key.hidden_pawn.is_some_and(|pawn| hangs_on(vm, actor, pawn)) {
                frame.seen = Seen::Nowhere;
            }
            (owner_only, frame)
        });
        // Outside the drawn reads: the zone, the level and their environment maps are not drawn fields.
        now.vertex_mesh_gated = crate::actors::vertex_mesh_gated(vm, actor);
        let (read_at, steady) = (self.mark, now.attachment.is_none() && !owner_only);
        let vm = &self.vm;
        let beyond = vm.beyond_cull_distance(actor, view_key.viewed);
        let others = || vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().chain(vm.store.objects_of(actor, classes::Actor::Skins).flatten()).chain((!steady).then(|| vm.view_chain(actor)).into_iter().flatten());
        match self.sent.get_mut(&actor) {
            Some(sent) => {
                (sent.read_at, sent.steady, sent.view, sent.time_dilation, sent.cull_volume, sent.beyond) = (read_at, steady, view_key, time_dilation, cull_volume, beyond);
                sent.others.clear();
                sent.others.extend(others());
                if sent.frame == now {
                    return;
                }
                if sent.frame.look != now.look {
                    let vm = &self.vm;
                    let (mesh, skeletal, sprite) = vm.store.reading_drawn(|| (mesh_actor(vm, actor), skeletal_actor(vm, actor), crate::actors::sprite_actor(vm, actor)));
                    // Outside the drawn reads: the corona's size and colour fields are not drawn fields.
                    let corona = crate::actors::corona_actor(vm, actor);
                    if corona.is_some() {
                        self.corona_quads.insert(actor);
                    } else {
                        self.corona_quads.remove(&actor);
                    }
                    frame.kept.spawned.push(Spawned { actor, mesh, skeletal, emitter: None, sprite, corona, restyled: true });
                }
                sent.frame.clone_from(&now);
                frame.actor_changes.push((actor, now));
            }
            None => {
                let others = others().collect();
                self.sent.insert(actor, Sent { frame: now.clone(), read_at, steady, view: view_key, time_dilation, cull_volume, beyond, others });
                frame.actor_changes.push((actor, now));
            }
        }
    }

    pub(in crate::play) fn draw_hud(&mut self, frame: &mut VmFrame, canvas: HudCanvas) {
        if frame.kept.travel.is_none() {
            self.hud_kept = self.hud(canvas).into();
            self.hud_view = self.view;
        }
        frame.hud = Arc::clone(&self.hud_kept);
        frame.hud_view = self.hud_view;
    }

    pub(in crate::play) fn hud(&mut self, HudCanvas { size: [width, height], hud_inset, window_pixels, frame_seconds }: HudCanvas) -> Vec<CanvasItem> {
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

    /// A vertex mesh's channel animates the mesh itself, where a skeletal one links a separate animation.
    fn vertex_channel(&mut self, actor: ObjectId) -> Option<VertexChannel> {
        let (channel, animation) = self.vm.anim_channel(actor, 0)?;
        if animation.is_none() || animation != self.vm.store.read_or(actor, classes::Actor::Mesh, None) {
            return None;
        }
        let (sequence, fraction) = (channel.sequence, channel.frame.max(0.0));
        Some(VertexChannel { sequence: self.lower_name(sequence), fraction })
    }

    pub(in crate::play) fn lower_name(&mut self, name: p2_vm::NameId) -> Arc<str> {
        let vm = &self.vm;
        let made = self.lower_names.entry(name).or_insert_with(|| {
            if name == p2_vm::NameId::NONE { Arc::from("") } else { Arc::from(vm.store.name(name).to_ascii_lowercase()) }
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
            .animations
            .entry(object)
            .or_insert_with(|| {
                let path = vm.store.object(object).path.clone();
                PlayedAnimation::load(vm, object, &path)
            })
            .clone()?;
        let index = *self.sequences.entry((object, sequence)).or_insert_with(|| animation.sequences.get(&self.vm.store.name(sequence).to_ascii_lowercase()).copied());
        let index = index?;
        let frames = animation.animation.sequences[index].num_frames.max(1) as f32;
        Some(ChannelPose { animation, sequence: index, time: frame * frames, looping, tween })
    }
}

fn hangs_on(vm: &Vm<Arc<Loader>>, actor: ObjectId, pawn: ObjectId) -> bool {
    actor == pawn || vm.store.read_or(actor, classes::Actor::Base, None) == Some(pawn) || vm.view_chain(actor).any(|other| other == pawn)
}

fn actor_frame(vm: &Vm<Arc<Loader>>, actor: ObjectId, view: Option<&p2_vm::PlayerView>, hud_drawn: &[ObjectId], names: &mut FxHashMap<p2_vm::NameId, Arc<str>>) -> ActorSnapshot {
    let (location, rotation) = location_rotation(vm, actor);
    let seen = match [p2_vm::ViewScene::Main, p2_vm::ViewScene::Child].map(|scene| vm.filtered_from_view(actor, view, scene, hud_drawn)) {
        [false, _] => Seen::Everywhere,
        [true, false] => Seen::InChildScenes,
        [true, true] => Seen::Nowhere,
    };
    ActorSnapshot {
        location,
        rotation,
        time_scale: vm.particle_time_scale(actor),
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
mod tests {
    use super::*;

    #[test]
    fn the_host_reads_of_an_actor_are_all_on_the_drawn_list() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let actor = vm.stub("Fixture.Thing0", "Actor");
        let mut names = FxHashMap::default();
        let frame = vm.store.reading_drawn(|| actor_frame(&vm, actor, None, &[], &mut names));
        assert!(frame.attachment.is_none() && !frame.gone);
        let restyle = vm.store.reading_drawn(|| (mesh_actor(&vm, actor), skeletal_actor(&vm, actor), crate::actors::sprite_actor(&vm, actor)));
        assert!(restyle.0.is_none() && restyle.1.is_none() && restyle.2.is_none());
    }
}
