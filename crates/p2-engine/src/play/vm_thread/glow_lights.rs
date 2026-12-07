use super::*;
use p2_render::world::frame_facts::{Glow, GlowSource, ScriptLight};
use p2_vm::classes;

pub(in crate::play) fn glows(vm: &Vm<Arc<Loader>>, actor: ObjectId) -> bool {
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
    let Some(p2_vm::Value::Float(whole)) = vm.store.default_value(vm.store.object(actor).class?, classes::Actor::LifeSpan) else { return None };
    let location = vm.store.read_or(actor, classes::Actor::Owner, None).map_or(values.location, |holder| vm.store.location(holder));
    Some(GlowSource { location, kind: Glow::Flash { light, age: whole - vm.store.read_or(actor, classes::Actor::LifeSpan, 0.0) } })
}

impl Simulation {
    pub(super) fn read_glows(&self, frame: &mut VmFrame) {
        let vm = &self.vm;
        let unlit = |actor: &&ObjectId| vm.store.read_or(**actor, classes::Actor::LightType, 0u8) == 0 && !vm.store.is_deleted(**actor);
        frame.glows.extend(self.glows.iter().filter(unlit).filter_map(|&actor| glow(vm, actor)));
    }
}
