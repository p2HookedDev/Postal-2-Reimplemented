use super::*;
use p2_render::world::frame_facts::{Glow, GlowSource, ScriptLight};
use p2_unreal::classes;

fn glows(vm: &Vm<Arc<Loader>>, actor: ObjectId) -> bool {
    [Kind::FireEmitter, Kind::XMuzzleFlashEmitter, Kind::MuzzleFlashAttachment].into_iter().any(|kind| vm.store.is_a(actor, kind))
}

fn glow(vm: &Vm<Arc<Loader>>, actor: ObjectId) -> Option<GlowSource> {
    let hidden = vm.store.read_or(actor, classes::Actor::bHidden, false);
    if vm.store.is_a(actor, Kind::FireEmitter) {
        let burning = vm.store.objects_of(actor, classes::Emitter::Emitters).flatten().next().is_some_and(|emitter| !vm.store.read_or(emitter, classes::ParticleEmitter::Disabled, false));
        return (burning && !hidden).then(|| GlowSource { location: vm.store.location(actor), kind: Glow::Fire { life_left: vm.store.read_or(actor, classes::Actor::LifeSpan, 0.0) } });
    }
    let values = crate::actors::light_values(vm, actor);
    let light = ScriptLight {
        rotation: values.rotation,
        effect: values.effect,
        brightness: values.brightness,
        hue: values.hue,
        saturation: values.saturation,
        radius: values.radius,
        cone: values.cone,
    };
    if vm.store.is_a(actor, Kind::MuzzleFlashAttachment) {
        return (!hidden && light.brightness > 0.0).then_some(GlowSource { location: values.location, kind: Glow::ShotFlash(light) });
    }
    let Some(p2_unreal::Value::Float(whole)) = vm.store.default_value(vm.store.object(actor).class?, classes::Actor::LifeSpan) else { return None };
    let location = vm.store.read_or(actor, classes::Actor::Owner, None).map_or(values.location, |holder| vm.store.location(holder));
    Some(GlowSource { location, kind: Glow::Flash { light, age: whole - vm.store.read_or(actor, classes::Actor::LifeSpan, 0.0) } })
}

const CORONA_CONE_WIDTH: f32 = 2.0;

fn in_view_cone(offset: Vector, forward: Vector, reach: f32) -> bool {
    let along = offset.dot(forward);
    along > 0.0 && (offset.size_squared() - along * along).max(0.0) <= (along * reach).powi(2)
}

impl LightReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        let coronas: Vec<ObjectId> = vm.object_ids().filter(|&actor| crate::actors::corona_skin(vm, actor).is_some()).collect();
        Self {
            dynamic: vm.object_ids().filter(|&actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false)).collect(),
            glows: vm.object_ids().filter(|&actor| glows(vm, actor)).collect(),
            clock: p2_render_cpu::LightClock::default(),
            corona_quads: coronas.iter().copied().filter(|&actor| crate::actors::is_corona(vm, actor)).collect(),
            coronas,
            written: Vec::new(),
        }
    }

    pub(super) fn update_lists(&mut self, vm: &Vm<Arc<Loader>>, new: &[ObjectId]) {
        let destroyed = |actor: ObjectId| vm.store.is_deleted(actor);
        track(&mut self.dynamic, new, &self.written, |actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false), destroyed);
        track(&mut self.glows, new, &[], |actor| glows(vm, actor), destroyed);
        track(&mut self.coronas, new, &self.written, |actor| crate::actors::corona_skin(vm, actor).is_some(), destroyed);
        self.written.clear();
    }

    pub(super) fn animate(&mut self, vm: &Vm<Arc<Loader>>, frame: &mut LightFrame) {
        let now = level_time(vm);
        let clock = &mut self.clock;
        frame.dynamic_lights.extend(
            self.dynamic
                .iter()
                .filter(|&&actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false))
                .filter_map(|&actor| Some((actor, clock.animate(crate::actors::mesh_light(vm, actor)?, now)))),
        );
    }

    pub(super) fn read_glows(&self, vm: &Vm<Arc<Loader>>, frame: &mut LightFrame) {
        let unlit = |actor: &&ObjectId| vm.store.read_or(**actor, classes::Actor::LightType, 0u8) == 0 && !vm.store.is_deleted(**actor);
        frame.glows.extend(self.glows.iter().filter(unlit).filter_map(|&actor| glow(vm, actor)));
    }

    pub(super) fn show_coronas(&mut self, vm: &mut Vm<Arc<Loader>>, view: Option<p2_unreal::PlayerView>, frame: &mut VmFrame) {
        let sight = view.map(|view| {
            let fov = vm.player_fov().unwrap_or(p2_unreal::DEFAULT_FOV);
            let reach = (fov.clamp(1.0, 170.0).to_radians() * 0.5).tan() * CORONA_CONE_WIDTH;
            (view, view.rotation.vector(), reach, vm.zones_seen_from(view.location))
        });
        for &light in &self.coronas {
            if !vm.store.read_or(light, classes::Actor::bCorona, false) {
                continue;
            }
            if !self.corona_quads.contains(&light)
                && let Some(corona) = crate::actors::corona_actor(vm, light)
            {
                self.corona_quads.insert(light);
                frame.kept.spawned.push(Spawned { actor: light, mesh: None, skeletal: None, emitter: None, sprite: None, corona: Some(corona), restyled: false });
            }
            let at = vm.store.location(light);
            if let Some((view, forward, reach, seen_zones)) = sight {
                let eye = view.location;
                let in_view = view.behind || in_view_cone(at - eye, forward, reach);
                if !in_view || seen_zones & (1u64 << (vm.zone_number_of(light) & 63)) == 0 || vm.corona_blocked(eye, at) {
                    continue;
                }
            }
            frame.lights.corona_shown.push((light, at, vm.store.rotation(light)));
        }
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
}
