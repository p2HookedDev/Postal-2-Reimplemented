use super::*;
use p2_unreal::classes;

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/particles.rs"]
mod tests;

impl ParticleReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            emitter_values: crate::emitter_changes::EmitterValues::default(),
            actor_beams: FxHashSet::default(),
            fluid_surfaces: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::FluidSurfaceInfo) && !vm.store.is_deleted(actor)).collect(),
            emitterless: FxHashSet::default(),
        }
    }

    pub(super) fn read_beam_ends(&mut self, vm: &mut Vm<Arc<Loader>>, frame: &mut ParticleFrame, spawned: &[Spawned]) {
        let mut observe = |actor, child, props: &EmitterProperties| {
            if props.kind != p2_particles::EmitterKind::Beam {
                return;
            }
            if props.beam.end_by == p2_particles::BeamEnd::Actor {
                self.actor_beams.insert((actor, child));
                let delay = props.initial_delay_range;
                if !props.disabled && delay.min.max(delay.max) <= 0.0 {
                    vm.update_beam_hit_list(child);
                }
            } else {
                self.actor_beams.remove(&(actor, child));
            }
        };
        for new in spawned {
            if let Some(group) = &new.emitter {
                for (&child, (props, _)) in group.objects.iter().zip(&group.emitters) {
                    observe(new.actor, child, props);
                }
            }
        }
        for batch in &frame.emitter_changes {
            for child in &batch.children {
                observe(batch.actor, child.object, &child.props);
            }
        }
        self.actor_beams.retain(|&(actor, child)| {
            if vm.store.is_deleted(actor) || !vm.store.objects_of(actor, classes::Emitter::Emitters).any(|id| id == Some(child)) {
                return false;
            }
            let locations = vm.store.objects_of(child, classes::BeamEmitter::HitActors)
                .map(|hit| hit.filter(|&target| !vm.store.is_deleted(target)).map(|target| vm.store.vector(target, classes::Actor::Location)))
                .collect();
            frame.beam_ends.push(BeamTargets { actor, child, locations });
            true
        });
    }

    pub(super) fn update_fluids(&mut self, vm: &Vm<Arc<Loader>>, new: &[ObjectId], frame: &mut ParticleFrame) {
        track(&mut self.fluid_surfaces, new, &[], |actor| vm.store.is_a(actor, Kind::FluidSurfaceInfo), |actor| vm.store.is_deleted(actor));
        fluid_touchers(vm, &self.fluid_surfaces, &mut frame.fluid_touchers);
    }
}

fn fluid_touchers(vm: &Vm<Arc<Loader>>, surfaces: &[ObjectId], touchers: &mut Vec<(ObjectId, Vec<p2_particles::FluidToucher>)>) {
    for &surface in surfaces {
        let Some(p2_unreal::Value::Array(touching)) = vm.store.get(surface, classes::Actor::Touching) else { continue };
        let disturbing: Vec<_> = touching
            .iter()
            .filter_map(|value| if let p2_unreal::Value::Object(Some(actor)) = value { Some(*actor) } else { None })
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
