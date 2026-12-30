impl ActorSnapshot {
    pub(crate) fn kept_at(location: [f32; 3], on: Option<ObjectId>) -> Self {
        let attachment = on.map(|base| BoneAttachment {
            base,
            bone: Arc::from("cylinder01"),
            bone_id: p2_unreal::NameId::NONE,
            relative_location: [0.0, 0.0, 98.0].into(),
            relative_rotation: [0; 3].into(),
        });
        Self {
            location: location.into(),
            rotation: [0; 3].into(),
            time_scale: 1.0,
            gone: false,
            seen: Seen::Everywhere,
            attachment,
            emitters_disabled: Vec::new(),
            look: 0,
            glow: 0,
            brush: false,
            vertex_mesh_gated: false,
        }
    }
}

impl PlayWorld {
    pub(crate) fn with_actors(actors: impl IntoIterator<Item = (ObjectId, ActorSnapshot)>) -> Self {
        let loader = Arc::new(Loader::new(&std::env::temp_dir(), &[]).expect("an empty folder loads"));
        let mut world = Self::new(Vm::new(Arc::clone(&loader)), loader, Vec3::ZERO, None, PathBuf::new());
        world.actors.extend(actors);
        world
    }

    pub(crate) fn ask_to_travel(&mut self, url: &str) {
        self.frame.kept.travel = Some(url.to_owned());
    }

    pub(crate) fn hide_placement(&mut self, actor: ObjectId) {
        let mut frame = VmFrame::default();
        frame.kept.spawned.push(Spawned { actor, mesh: None, skeletal: None, emitter: None, sprite: None, corona: None, restyled: true });
        self.ready = Some(frame);
        assert!(self.present(0));
    }

    pub(crate) fn report_look(&mut self, actor: ObjectId, mesh: Option<MeshActor>) {
        self.frame.kept.spawned.push(Spawned { actor, mesh, skeletal: None, emitter: None, sprite: None, corona: None, restyled: true });
    }

    pub(crate) fn destroy(&mut self, actor: ObjectId) {
        self.actors.insert(actor, ActorSnapshot { gone: true, ..ActorSnapshot::kept_at([0.0; 3], None) });
    }

    pub(crate) fn select_material(&mut self, switch: &str, choice: &str) {
        self.frame.scene.material_switches.push((switch.to_owned(), Some(choice.to_owned())));
    }

    pub(crate) fn show_canvas(&mut self, items: Vec<CanvasItem>, draws: CanvasDraws) {
        self.frame.hud.items = items.into();
        self.frame.hud.draws = Arc::new(draws);
        self.presented = true;
    }

    pub(crate) fn next_canvas(&mut self, view: p2_unreal::PlayerView, items: Vec<CanvasItem>, draws: CanvasDraws, step: f32) {
        let hud = HudFrame { items: items.into(), view: Some(view), draws: Arc::new(draws), ..HudFrame::default() };
        self.ready = Some(VmFrame { step, hud, ..VmFrame::default() });
        assert!(self.present(0), "the report is presented");
    }

    pub(crate) fn pass_time(&mut self, seconds: f32) {
        self.shown.frame(seconds);
    }

    pub(crate) fn set_hud_view(&mut self, view: p2_unreal::PlayerView) {
        self.frame.hud.view = Some(view);
    }

    pub(crate) fn set_show_flags(&mut self, flags: u32) {
        self.frame.render.show_flags = Some(flags);
    }

    pub(crate) fn present_step(&mut self, step: f32) {
        (self.frame.step, self.frame_time) = (step, step);
    }

    pub(crate) fn report_actors(&mut self, changes: impl IntoIterator<Item = (ObjectId, ActorSnapshot)>) {
        self.ready = Some(VmFrame { actor_changes: changes.into_iter().collect(), ..VmFrame::default() });
        assert!(self.present(0));
    }

    pub(crate) fn read_pose(&mut self, actor: ObjectId, pose: Option<ActorPose>) {
        self.frame.poses.insert(actor, pose);
    }
}
