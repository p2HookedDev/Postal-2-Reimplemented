use super::*;
use p2_vm::classes;

impl Simulation {
    fn pass_switches(vm: &Vm<Arc<Loader>>, switches: &mut Vec<(ObjectId, Option<Option<ObjectId>>)>, new: &[ObjectId], frame: &mut VmFrame) {
        switches.extend(new.iter().filter(|&&object| vm.store.is_a(object, Kind::MaterialSwitch)).map(|&object| (object, None)));
        for (switch, last) in switches {
            if vm.store.object(*switch).class.is_none() {
                continue;
            }
            let now = vm.store.read_or(*switch, classes::Modifier::Material, None);
            if *last != Some(now) {
                *last = Some(now);
                frame.kept.material_switches.push((vm.store.object(*switch).path.clone(), now.map(|material| vm.store.object(material).path.clone())));
            }
        }
    }

    fn animate_dynamic_lights(&mut self, frame: &mut VmFrame) {
        let vm = &self.vm;
        let now = level_time(vm);
        let clock = &mut self.light_clock;
        frame.dynamic_lights.extend(
            self.lights
                .iter()
                .filter(|&&actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false))
                .filter_map(|&actor| Some((actor, clock.animate(crate::actors::mesh_light(vm, actor)?, now)))),
        );
    }

    /// Where each actor-end beam's actors stand: found by tag once, then followed until the end point count changes.
    pub(in crate::play) fn read_beam_ends(&mut self, frame: &mut VmFrame, requests: &[((ObjectId, usize), Vec<String>)]) {
        let vm = &self.vm;
        for (request, tags) in requests {
            let found = self.beam_actors.entry(*request).or_default();
            if found.len() != tags.len() {
                *found = tags.iter().map(|tag| vm.actor_tagged(tag)).collect();
            }
            let locations = found.iter().map(|&actor| actor.filter(|&actor| !vm.store.is_deleted(actor)).map(|actor| vm.store.vector(actor, classes::Actor::Location))).collect();
            frame.beam_ends.push((*request, locations));
        }
    }

    pub(in crate::play) fn read_after_hud(&mut self, frame: &mut VmFrame, watched: &[ObjectId], sounding: &[ObjectId], forces: bool, photo: photo::PhotoMode) {
        let mut started = Instant::now();
        let mut part = |frame: &mut VmFrame, name: &'static str| frame.part(name, std::mem::replace(&mut started, Instant::now()));
        self.begin_reads(photo);
        self.read_hud_actors(frame);
        let new: Vec<ObjectId> = self.vm.object_ids().skip(self.seen).collect();
        self.seen += new.len();
        self.read_spawned(frame, &new);
        part(frame, "after hud: hud actors and spawned");
        for index in 0..self.hud_drawn.len() {
            let actor = self.hud_drawn[index];
            self.pass_actor(actor, frame);
        }
        for &actor in watched.iter().chain(&new) {
            self.pass_actor(actor, frame);
        }
        part(frame, "after hud: watched actors");
        self.update_tracked_lists(frame, &new);
        self.animate_dynamic_lights(frame);
        self.read_glows(frame);
        part(frame, "after hud: lights, switches, coronas");
        self.recent.swap(0, 1);
        self.recent[0] = new;
        self.take_host_commands(frame);
        part(frame, "after hud: host commands");
        let vm = &self.vm;
        frame.kept.emitter_changes = self.emitter_values.changes(vm, watched, self.mark);
        part(frame, "after hud: emitter changes");
        if forces {
            frame.forces.extend(vm.drag_actors().map(|(location, velocity, radius, scale, cylinder)| ActorForce { location, velocity, radius, scale, cylinder }));
        }
        frame.fov = self.vm.player_fov();
        frame.show_flags = self.vm.viewer_show_flags();
        frame.render_mode = self.vm.viewer_render_mode();
        frame.screen = self.vm.player().map(|player| self.vm.screen_effects(player));
        let vm = &self.vm;
        frame.movies.extend(vm.movie_textures().filter_map(|(texture, movie)| Some((vm.store.object(texture).path.clone(), movie, vm.movie(movie)?.clone()))));
        frame.paused = vm.paused();
        frame.level_time = level_time(vm);
        frame.time_dilation = vm.time_dilation();
        frame.quit = self.quit;
        self.read_audio(frame, sounding);
        self.read_settings(frame);
        self.read_zone_fogs(frame);
        self.read_scene_links(frame);
        frame.volume_fog = self.volume_fog();
    }

    fn volume_fog(&self) -> Option<p2_render::world::scene::ZoneFog> {
        let vm = &self.vm;
        let target = self.view?.actor?;
        let volume = vm.store.read_or(target, if vm.store.is_a(target, Kind::Pawn) { classes::Pawn::HeadVolume } else { classes::Actor::PhysicsVolume }, None)?;
        crate::actors::zone_fog(vm, volume)
    }

    fn read_hud_actors(&mut self, frame: &mut VmFrame) {
        self.hud_drawn.clear();
        self.hud_drawn.extend(frame.hud.iter().filter_map(|item| if let CanvasItem::Actor { actor, .. } = item { Some(*actor) } else { None }));
        self.view_key.hud = std::hash::BuildHasher::hash_one(&rustc_hash::FxBuildHasher, &self.hud_drawn);
        let drawn = &self.hud_drawn;
        self.hud_looks.retain(|actor, _| drawn.contains(actor));
        for index in 0..self.hud_drawn.len() {
            let actor = self.hud_drawn[index];
            let look = actor_look(&self.vm, actor);
            if self.hud_looks.insert(actor, look) != Some(look) {
                let model = self.canvas_model(actor);
                frame.canvas_models.push((actor, model));
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = frame.poses.entry(actor) {
                entry.insert(self.actor_pose(actor));
                self.posed.insert(actor);
            }
        }
    }

    fn canvas_model(&mut self, actor: ObjectId) -> CanvasModel {
        if let Some(model) = mesh_actor(&self.vm, actor) {
            return CanvasModel::Static(model);
        }
        if let Some(mesh) = self.actor_mesh(actor) {
            return CanvasModel::Skeletal(mesh);
        }
        if self.unmeshed.insert(actor) {
            let vm = &self.vm;
            let path = |property: p2_vm::native::Field<Option<ObjectId>>| match vm.store.get(actor, property) {
                Some(p2_vm::Value::Object(Some(object))) => vm.store.object(object).path.clone(),
                _ => "None".to_owned(),
            };
            bevy::log::warn!(
                "HUD actor {} ({actor:?}) draws neither a static nor a skeletal mesh: DrawType {:?}, Mesh {}, StaticMesh {}",
                vm.store.object(actor).path,
                vm.store.get(actor, classes::Actor::DrawType),
                path(classes::Actor::Mesh),
                path(classes::Actor::StaticMesh)
            );
        }
        CanvasModel::Nothing
    }

    fn read_spawned(&mut self, frame: &mut VmFrame, new: &[ObjectId]) {
        for &actor in new {
            let vm = &self.vm;
            let Some(class) = vm.store.object(actor).class else { continue };
            if vm.store.is_a(actor, Kind::Emitter)
                && !vm.store.is_deleted(actor)
                && crate::actors::emitter_objects(vm, actor).is_empty()
                && matches!(vm.store.default_value(class, classes::Emitter::Emitters), Some(p2_vm::Value::Array(items)) if !items.is_empty())
            {
                let class = vm.store.name(vm.store.class(class).name).to_owned();
                if self.emitterless.insert(class.clone()) {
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
                        self.corona_quads.insert(s.actor);
                    }
                }),
        );
    }

    fn update_tracked_lists(&mut self, frame: &mut VmFrame, new: &[ObjectId]) {
        let vm = &self.vm;
        let destroyed = |actor: ObjectId| vm.store.is_deleted(actor);
        track(&mut self.lights, new, |actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false), destroyed);
        track(&mut self.glows, new, |actor| glows(vm, actor), destroyed);
        track(&mut self.volumes, new, |actor| vm.store.is_a(actor, Kind::Volume), destroyed);
        track(&mut self.corona_lights, new, |actor| crate::actors::corona_skin(vm, actor).is_some(), destroyed);
        track(&mut self.fluid_surfaces, new, |actor| vm.store.is_a(actor, Kind::FluidSurfaceInfo), destroyed);
        Self::pass_switches(vm, &mut self.switches, new, frame);
        fluid_touchers(vm, &self.fluid_surfaces, &mut frame.fluid_touchers);
        let sight = self.view.map(|view| {
            let fov = self.vm.player_fov().unwrap_or(p2_vm::DEFAULT_FOV);
            let reach = (fov.clamp(1.0, 170.0).to_radians() * 0.5).tan() * CORONA_CONE_WIDTH;
            (view, view.rotation.vector(), reach, self.vm.zones_seen_from(view.location))
        });
        for &light in &self.corona_lights {
            if !self.vm.store.read_or(light, classes::Actor::bCorona, false) {
                continue;
            }
            if !self.corona_quads.contains(&light)
                && let Some(corona) = crate::actors::corona_actor(&self.vm, light)
            {
                self.corona_quads.insert(light);
                frame.kept.spawned.push(Spawned { actor: light, mesh: None, skeletal: None, emitter: None, sprite: None, corona: Some(corona), restyled: false });
            }
            let at = self.vm.store.location(light);
            if let Some((view, forward, reach, seen_zones)) = sight {
                let eye = view.location;
                let in_view = view.behind || in_view_cone(at - eye, forward, reach);
                let zone_seen = seen_zones & (1u64 << (self.vm.zone_number(at) & 63)) != 0;
                if !in_view || !zone_seen || self.vm.corona_blocked(eye, at) {
                    continue;
                }
            }
            frame.corona_shown.push((light, at, self.vm.store.rotation(light)));
        }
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
        frame.kept.plings.append(&mut self.vm.actor_fx.plings);
        frame.person_hits.append(&mut self.vm.actor_fx.person_hits);
        frame.heads_lost.append(&mut self.vm.actor_fx.heads_lost);
        frame.severed_limbs.extend(self.vm.severed_limbs());
        frame.fluid_hits.append(&mut self.vm.actor_fx.fluid_hits);
        frame.kept.projector_actors = self.vm.projector_actors();
        let vm = &self.vm;
        for command in commands {
            match command {
                HostCommand::Projector(event) => frame.kept.projections.push(match event {
                    ProjectorEvent::Attach(actor) => (event, projector_actor(vm, actor)),
                    ProjectorEvent::Detach(_) | ProjectorEvent::Abandon(..) => (event, None),
                }),
                HostCommand::Particle(command) => frame.kept.particles.push(command.with_properties(|emitter| emitter_properties(vm, emitter))),
                HostCommand::Window(request) => frame.kept.window = Some(request),
                HostCommand::Quit => self.quit = true,
                HostCommand::SetMouse([x, y]) => frame.kept.set_mouse = Some([x as f32, y as f32]),
                HostCommand::SaveGame { slot, save } => crate::saves::write(slot, save),
                HostCommand::OpenUrl(url) => open_url(&url),
                HostCommand::Screenshot => frame.kept.screenshot = true,
                _ => {}
            }
        }
    }

    fn read_zone_fogs(&mut self, frame: &mut VmFrame) {
        let vm = &self.vm;
        let fog_of = |actor: &Option<ObjectId>| actor.and_then(|actor| crate::actors::zone_fog(vm, actor));
        if !self.zone_actors.iter().map(fog_of).eq(self.zone_fogs_sent.iter().copied()) {
            self.zone_fogs_sent = self.zone_actors.iter().map(fog_of).collect();
            frame.kept.zone_fogs = Some(self.zone_fogs_sent.clone());
        }
    }

    fn read_settings(&mut self, frame: &mut VmFrame) {
        let changed = self.vm.take_changed_settings();
        if let Some(settings) = &changed {
            p2_host::settings::save_settings(settings);
        }
        if changed.is_some() || !std::mem::replace(&mut self.settings_sent, true) {
            let vm = &mut self.vm;
            frame.kept.settings = Some(p2_host::settings::Settings::read(|query| vm.get_command(query)));
        }
    }
}

fn fluid_touchers(vm: &Vm<Arc<Loader>>, surfaces: &[ObjectId], touchers: &mut Vec<(ObjectId, Vec<p2_particles::FluidToucher>)>) {
    for &surface in surfaces {
        let Some(p2_vm::Value::Array(touching)) = vm.store.get(surface, classes::Actor::Touching) else { continue };
        let disturbing: Vec<_> = touching
            .iter()
            .filter_map(|value| if let p2_vm::Value::Object(Some(actor)) = value { Some(*actor) } else { None })
            .filter(|&actor| vm.store.read_or(actor, classes::Actor::bDisturbFluidSurface, false))
            .map(|actor| p2_particles::FluidToucher {
                location: vm.store.location(actor),
                velocity: vm.velocity(actor),
                radius: vm.store.read_or(actor, classes::Actor::CollisionRadius, 0.0),
            })
            .collect();
        if !disturbing.is_empty() {
            touchers.push((surface, disturbing));
        }
    }
}

fn level_time(vm: &Vm<Arc<Loader>>) -> f32 {
    vm.level().map_or(0.0, |level| vm.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0))
}

const CORONA_CONE_WIDTH: f32 = 2.0;

fn in_view_cone(offset: Vector, forward: Vector, reach: f32) -> bool {
    let along = offset.dot(forward);
    along > 0.0 && (offset.size_squared() - along * along).max(0.0) <= (along * reach).powi(2)
}

fn track(list: &mut Vec<ObjectId>, new: &[ObjectId], joins: impl Fn(ObjectId) -> bool, gone: impl Fn(ObjectId) -> bool) {
    list.extend(new.iter().copied().filter(|&actor| joins(actor)));
    list.retain(|&actor| !gone(actor));
}

fn open_url(url: &str) {
    let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Err(error) = std::process::Command::new(opener).arg(url).spawn() {
        bevy::log::warn!("opening {url}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corona_cone_holds_what_is_in_front_within_its_reach() {
        let forward = Vector::from([1.0, 0.0, 0.0]);
        assert!(in_view_cone([100.0, 150.0, 0.0].into(), forward, 2.0));
        assert!(!in_view_cone([100.0, 250.0, 0.0].into(), forward, 2.0));
        assert!(!in_view_cone([-100.0, 0.0, 0.0].into(), forward, 2.0));
    }

    #[test]
    fn tracked_list_adds_joiners_in_order_and_drops_the_gone() {
        let id = ObjectId::from_index;
        let mut list = vec![id(1), id(4)];
        track(&mut list, &[id(6), id(7), id(8)], |actor| [id(6), id(8)].contains(&actor), |actor| actor == id(4));
        assert_eq!(list, [id(1), id(6), id(8)]);
        track(&mut list, &[], |_| true, |_| false);
        assert_eq!(list, [id(1), id(6), id(8)]);
    }
}
