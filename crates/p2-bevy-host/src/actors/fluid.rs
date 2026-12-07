use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_particles::{FluidOscillator, FluidSettings, FluidSurface};
use p2_unreal::{Kind, ObjectId, Vm, classes};

pub(crate) struct FluidActor {
    pub(crate) object: ObjectId,
    pub(crate) surface: FluidSurface,
    pub(crate) skin: Option<String>,
    pub(crate) bounds: (Vector, Vector),
    pub(crate) show_box: bool,
    pub(crate) hidden: bool,
}

const BOX_HALF_HEIGHT: f32 = 5.0;

pub(crate) fn fluid_actor(vm: &Vm<Arc<Loader>>, actor: ObjectId, seed: u32) -> Option<FluidActor> {
    use p2_unreal::Value;
    use p2_unreal::native::Field;
    if !vm.store.is_a(actor, Kind::FluidSurfaceInfo) {
        return None;
    }
    let float = |object: ObjectId, property: Field<f32>, default: f32| match vm.store.get(object, property) {
        Some(Value::Float(value)) => value,
        _ => default,
    };
    let byte = |object: ObjectId, property: Field<u8>, default: u8| match vm.store.get(object, property) {
        Some(Value::Byte(value)) => value,
        _ => default,
    };
    let int = |property: Field<i32>, default: i32| match vm.store.get(actor, property) {
        Some(Value::Int(value)) => value,
        _ => default,
    };
    let d = FluidSettings::default();
    let noise_strength = match vm.store.get(actor, classes::FluidSurfaceInfo::FluidNoiseStrength) {
        Some(Value::Struct(range)) => match range.as_slice() {
            [Value::Float(min), Value::Float(max), ..] => (*min, *max),
            _ => d.noise_strength,
        },
        _ => d.noise_strength,
    };
    let settings = FluidSettings {
        hexagonal: byte(actor, classes::FluidSurfaceInfo::FluidGridType, u8::from(d.hexagonal)) == 1,
        spacing: float(actor, classes::FluidSurfaceInfo::FluidGridSpacing, d.spacing),
        x_size: int(classes::FluidSurfaceInfo::FluidXSize, d.x_size),
        y_size: int(classes::FluidSurfaceInfo::FluidYSize, d.y_size),
        height_scale: float(actor, classes::FluidSurfaceInfo::FluidHeightScale, d.height_scale),
        speed: float(actor, classes::FluidSurfaceInfo::FluidSpeed, d.speed),
        damping: float(actor, classes::FluidSurfaceInfo::FluidDamping, d.damping),
        noise_frequency: float(actor, classes::FluidSurfaceInfo::FluidNoiseFrequency, d.noise_frequency),
        noise_strength,
        u_tiles: float(actor, classes::FluidSurfaceInfo::UTiles, d.u_tiles),
        u_offset: float(actor, classes::FluidSurfaceInfo::UOffset, d.u_offset),
        v_tiles: float(actor, classes::FluidSurfaceInfo::VTiles, d.v_tiles),
        v_offset: float(actor, classes::FluidSurfaceInfo::VOffset, d.v_offset),
        alpha_curve_scale: float(actor, classes::FluidSurfaceInfo::AlphaCurveScale, d.alpha_curve_scale),
        alpha_height_scale: float(actor, classes::FluidSurfaceInfo::AlphaHeightScale, d.alpha_height_scale),
        alpha_max: byte(actor, classes::FluidSurfaceInfo::AlphaMax, d.alpha_max),
        ripple_velocity_factor: float(actor, classes::FluidSurfaceInfo::RippleVelocityFactor, d.ripple_velocity_factor),
        warm_up_time: float(actor, classes::FluidSurfaceInfo::WarmUpTime, d.warm_up_time),
        update_rate: float(actor, classes::FluidSurfaceInfo::UpdateRate, d.update_rate),
    };
    let clamp_bitmap = match vm.store.get(actor, classes::FluidSurfaceInfo::ClampBitmap) {
        Some(Value::Array(words)) => words.iter().map(|word| if let Value::Int(word) = word { *word } else { 0 }).collect(),
        _ => Vec::new(),
    };
    let skin = match vm.store.get(actor, classes::Actor::Skins) {
        Some(Value::Array(skins)) => match skins.first() {
            Some(Value::Object(Some(material))) => Some(vm.store.object(*material).path.clone()),
            _ => None,
        },
        _ => None,
    };
    let location = vm.store.location(actor);
    let mut surface = FluidSurface::new(settings, location, clamp_bitmap, seed);
    surface.oscillators = vm
        .actors()
        .filter(|&o| !vm.store.is_deleted(o) && vm.store.is_a(o, Kind::FluidSurfaceOscillator) && vm.store.get(o, classes::FluidSurfaceOscillator::FluidInfo) == Some(Value::Object(Some(actor))))
        .map(|o| FluidOscillator {
            location: vm.store.location(o),
            frequency: float(o, classes::FluidSurfaceOscillator::Frequency, 1.0),
            phase: byte(o, classes::FluidSurfaceOscillator::Phase, 0),
            strength: float(o, classes::FluidSurfaceOscillator::Strength, 10.0),
            radius: float(o, classes::FluidSurfaceOscillator::Radius, 0.0),
            time: 0.0,
        })
        .collect();
    let s = &surface.settings;
    let half = Vector::new((s.x_size - 1).max(0) as f32 * 0.5 * s.spacing, (s.y_size - 1).max(0) as f32 * 0.5 * s.spacing * s.row_spacing(), BOX_HALF_HEIGHT);
    let show_box = vm.store.read_or(actor, classes::FluidSurfaceInfo::bShowBoundingBox, false);
    Some(FluidActor { object: actor, bounds: (location - half, location + half), show_box, skin, hidden: vm.store.read_or(actor, classes::Actor::bHidden, false), surface })
}
