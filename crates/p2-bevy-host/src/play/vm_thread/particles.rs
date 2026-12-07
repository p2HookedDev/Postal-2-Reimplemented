use super::*;
use p2_unreal::classes;

impl ParticleReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            emitter_values: crate::emitter_changes::EmitterValues::default(),
            beam_actors: FxHashMap::default(),
            fluid_surfaces: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::FluidSurfaceInfo) && !vm.store.is_deleted(actor)).collect(),
            emitterless: FxHashSet::default(),
        }
    }

    pub(super) fn read_beam_ends(&mut self, vm: &Vm<Arc<Loader>>, frame: &mut ParticleFrame, requests: &[((ObjectId, usize), Vec<String>)]) {
        for (request, tags) in requests {
            let found = self.beam_actors.entry(*request).or_default();
            if found.len() != tags.len() {
                *found = tags.iter().map(|tag| vm.actor_tagged(tag)).collect();
            }
            let locations = found.iter().map(|&actor| actor.filter(|&actor| !vm.store.is_deleted(actor)).map(|actor| vm.store.vector(actor, classes::Actor::Location))).collect();
            frame.beam_ends.push((*request, locations));
        }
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
