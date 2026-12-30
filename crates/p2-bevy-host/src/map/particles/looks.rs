use super::*;
use crate::emitter_changes::EmitterBatch;
use p2_particles::{EmitterProperties, EmitterSettings};
use p2_host::settings::{ModernLevel, Settings};

fn material_changed(was: &EmitterProperties, now: &EmitterProperties) -> bool {
    if was.kind != now.kind || was.disable_fogging != now.disable_fogging {
        return true;
    }
    if now.kind == EmitterKind::Mesh {
        if was.use_mesh_blend_mode != now.use_mesh_blend_mode {
            return true;
        }
        if now.use_mesh_blend_mode {
            return was.use_particle_color != now.use_particle_color;
        }
        if was.render_two_sided != now.render_two_sided {
            return true;
        }
    } else if was.accepts_projectors != now.accepts_projectors
        || was.use_direction_as != now.use_direction_as
        || (was.blend_between_subdivisions && !was.use_random_subdivision) != (now.blend_between_subdivisions && !now.use_random_subdivision)
    {
        return true;
    }
    was.draw_style != now.draw_style || was.alpha_ref != now.alpha_ref || was.alpha_test != now.alpha_test
        || was.z_test != now.z_test || was.z_write != now.z_write
}

impl Session {
    pub(in crate::map) fn refresh_particle_looks(&mut self, t: &mut SpawnTargets) {
        let Some(world) = t.play.world_mut() else { return };
        t.particles.change_looks(world.take_emitter_changes(), world.take_emitter_settings());
        if t.particles.look_updates.is_empty() {
            return;
        }
        let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) else { return };
        let started = std::time::Instant::now();
        t.particles.resolve_looks(t.spawned, &t.assets.meshes,
            |spawned, path| actor_image(&spawned.actor_textures, &mut spawned.texture_builds, game, t.assets, path),
            |spawned, key| {
                let build = ModelBuild::start(game, t.assets, &self.vm_animations, &self.animations, key);
                spawned.spawn_builds.insert(key.clone(), build);
            },
        );
        t.times.add("spawned: emitters: textures", started);
    }
}

impl ParticleActor {
    fn mesh_look(&mut self, index: usize, sections: &[SectionView], meshes: &Assets<Mesh>) -> MeshEmitterLook {
        self.cached_live = None;
        self.draws[index].mesh_reach = Some(mesh_reach(sections, meshes));
        let mut props = self.simulation.emitters()[index].props().clone();
        props.disable_fogging |= self.simulation.settings().disable_fogging;
        MeshEmitterLook { parent: self.parent, order: index as u32, sections: sections.to_vec(), props }
    }
}

impl Particles {
    pub(in crate::map) fn follow_gpu_particles(&mut self, settings: Option<&Settings>) {
        let enabled = settings.is_some_and(|s| s.modern_level(ModernLevel::GpuParticles) > 0);
        if enabled && !self.gpu_particles {
            for p in &self.actors {
                for (index, draw) in p.draws.iter().enumerate() {
                    if draw.path.is_some() && draw.pending_model.is_none() {
                        self.look_updates.push((p.actor, index));
                    }
                }
            }
        }
        self.gpu_particles = enabled;
    }

    pub(super) fn change_looks(&mut self, changes: Vec<EmitterBatch>, settings: Vec<(ObjectId, EmitterSettings)>) {
        let mut reindex = false;
        for batch in changes {
            let actor = batch.actor;
            let Some(&slot) = self.actor_slots.get(&actor) else { continue };
            let p = &mut self.actors[slot];
            p.cached_live = None;
            let moved = batch.apply(&mut p.simulation, &mut p.objects, &mut p.slots, |index, previous, properties, path| {
                let draw = &mut p.draws[index];
                if draw.path != path || material_changed(previous, properties) {
                    draw.path = path;
                    self.look_updates.push((actor, index));
                }
            });
            let Some(looks) = moved else { continue };
            reindex = true;
            p.bounds = None;
            p.zone_box = None;
            if p.removal == Removal::Asked {
                p.removal = Removal::Running;
            }
            self.look_updates.retain(|&(owner, _)| owner != actor);
            self.born.retain(|look| look.parent != p.parent);
            self.born_meshes.retain(|look| look.parent != p.parent);
            for index in 0..p.draws.len() {
                if looks.get(index).is_none_or(|(old, _)| *old != Some(index)) {
                    self.cleared.push((p.parent, index as u32));
                }
            }
            let previous = std::mem::take(&mut p.draws);
            for (index, (old, path)) in looks.into_iter().enumerate() {
                let (source, disabled) = if let Some(was) = old {
                    (previous[was].source, previous[was].disabled)
                } else {
                    let source = p.next_source;
                    p.next_source += 1;
                    (source, p.simulation.emitters()[index].props().disabled)
                };
                p.draws.push(EmitterDraw { source, disabled, path, ..Default::default() });
                self.look_updates.push((actor, index));
            }
        }
        if reindex {
            self.index_particle_emitters(0);
        }
        for (actor, settings) in settings {
            let Some(&slot) = self.actor_slots.get(&actor) else { continue };
            let p = &mut self.actors[slot];
            if settings.disable_fogging != p.simulation.settings().disable_fogging {
                self.look_updates.extend((0..p.draws.len()).map(|index| (actor, index)));
            }
            p.simulation.set_settings(settings);
        }
    }

    pub(super) fn resolve_looks(
        &mut self,
        spawned: &mut SpawnedActors,
        meshes: &Assets<Mesh>,
        mut image: impl FnMut(&mut SpawnedActors, &str) -> Option<Handle<Image>>,
        mut start_mesh: impl FnMut(&mut SpawnedActors, &ModelKey),
    ) {
        self.look_updates.sort_unstable();
        self.look_updates.dedup();
        for (actor, index) in self.look_updates.drain(..) {
            let Some(&slot) = self.actor_slots.get(&actor) else { continue };
            let p = &mut self.actors[slot];
            let (Some(draw), Some(emitter)) = (p.draws.get_mut(index), p.simulation.emitters().get(index)) else { continue };
            let (parent, order) = (p.parent, index as u32);
            draw.pending_model = None;
            draw.mesh_reach = None;
            let props = emitter.props();
            if let Some(path) = &draw.path {
                if props.kind == EmitterKind::Mesh {
                    let key = static_model_key(path, &[]);
                    match spawned.spawn_models.get(&key) {
                        Some(Some(SpawnModel::Static { sections, .. })) => {
                            self.born_meshes.push(p.mesh_look(index, sections, meshes));
                            continue;
                        }
                        Some(_) => {}
                        None => {
                            if !spawned.spawn_builds.contains_key(&key) {
                                start_mesh(spawned, &key);
                            }
                            draw.pending_model = Some(key);
                        }
                    }
                } else if let Some(image) = image(spawned, path) {
                    self.born.push(EmitterLook {
                        parent, order, after_serial: emitter.last_serial(), image, props: props.clone(), name: path.clone(),
                        fogless: p.simulation.settings().disable_fogging,
                    });
                    continue;
                }
            }
            self.cleared.push((parent, order));
        }
    }

    pub(in crate::map) fn attach_late_meshes(&mut self, model: Option<&SpawnModel>, key: &ModelKey, meshes: &Assets<Mesh>) {
        for p in &mut self.actors {
            for index in 0..p.draws.len() {
                if p.draws[index].pending_model.as_ref() != Some(key) {
                    continue;
                }
                p.draws[index].pending_model = None;
                if let Some(SpawnModel::Static { sections, .. }) = model {
                    self.born_meshes.push(p.mesh_look(index, sections, meshes));
                }
            }
        }
    }
}
