use super::*;
use p2_math::Rotator;
use p2_render_cpu::LightEffect;
use rustc_hash::FxHashMap;

#[test]
fn map_lights_match_the_sun_and_fills_worked_out_directly() {
    let sun = |brightness: f32, pitch: i32, x: f32| MeshLight {
        effect: LightEffect::Sunlight,
        rotation: Rotator { pitch, yaw: 0, roll: 0 },
        brightness,
        location: p2_math::Vector::new(x, 0.0, 0.0),
        ..MeshLight::default()
    };
    let lights = [sun(128.0, -16384, 1.0), sun(64.0, -16384, 2.0), sun(40.0, -8192, 3.0)];
    let environment = Arc::new(LightEnvironment::new(FxHashMap::from_iter(lights.into_iter().enumerate().map(|(key, light)| (key as i32, light))), Vec::new(), 1.0));
    let map = MapLights::new(&environment);
    assert_eq!(map.sun, environment.sun);
    assert_eq!(map.sun_color, sun_color(environment.sun_set()));
    assert_eq!(map.fills, fill_suns(environment.sun_set()));
    assert_eq!(map.fills.len(), 1);
    assert!(map.is_for(&environment));
}
