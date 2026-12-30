use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_shader_tells_the_light_kinds_by_the_same_numbers() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/actor_light.wesl"));
    for (name, kind) in [("SPOT_KIND", LightKind::Spot), ("SUN_KIND", LightKind::Sun), ("LAMP_KIND", LightKind::Lamp), ("FILL_KIND", LightKind::Fill)] {
        assert_eq!(shader_const(shader, name), f64::from(kind as u32), "{name}");
    }
}
use p2_assets::Model;
use p2_collision::{MeshCollision, MeshSet};
use p2_math::Rotator;
use p2_render_cpu::LightEffect;
use rustc_hash::FxHashMap;
use std::sync::Arc;

const DOWN: Rotator = Rotator { pitch: -16384, yaw: 0, roll: 0 };

fn level(meshes: Vec<MeshCollision>) -> StaticCollision {
    let meshes: Vec<_> = meshes.into_iter().map(Arc::new).collect();
    StaticCollision {
        model: Model::default(),
        terrains: Vec::new(),
        mesh_set: MeshSet::new(&meshes),
        solid_meshes: Vec::new(),
        solid_set: MeshSet::default(),
        meshes,
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    }
}

fn roof() -> MeshCollision {
    let corners = [[-1000.0, -1000.0, 100.0], [1000.0, -1000.0, 100.0], [1000.0, 1000.0, 100.0], [-1000.0, 1000.0, 100.0]];
    let [a, b, c, d] = corners;
    MeshCollision::placed([[a, b, c], [a, c, d], [c, b, a], [d, c, a]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO)
}

fn lamp(location: Vector) -> MeshLight {
    MeshLight { location, radius: 8.0, brightness: 255.0, ..MeshLight::default() }
}

fn environment(extra: Vec<MeshLight>) -> Arc<LightEnvironment> {
    let sun = MeshLight { effect: LightEffect::Sunlight, rotation: DOWN, brightness: 128.0, ..MeshLight::default() };
    let lights = FxHashMap::from_iter([sun].into_iter().chain(extra).enumerate().map(|(key, light)| (key as i32, light)));
    Arc::new(LightEnvironment::new(lights, vec![[0.1, 0.2, 0.3]], 1.0))
}

fn kinds(lighting: &SkinnedLighting) -> Vec<u32> {
    lighting.lights[..lighting.count as usize].iter().map(|light| light.kind).collect()
}

#[test]
fn the_weapon_takes_the_sun_its_fills_and_the_near_lamps() {
    let fill = MeshLight { effect: LightEffect::Sunlight, rotation: Rotator { pitch: -8192, yaw: 0, roll: 0 }, brightness: 64.0, ..MeshLight::default() };
    let special = MeshLight { special_lit: true, ..lamp(Vector::new(120.0, 0.0, 0.0)) };
    let environment = environment(vec![fill, lamp(Vector::new(100.0, 0.0, 0.0)), lamp(Vector::new(5000.0, 0.0, 0.0)), special]);
    let lighting = view_model_lighting(&environment, &MapLights::new(&environment), &level(Vec::new()), Vec3::ZERO, Vector::ZERO, 0.0);
    assert_eq!(kinds(&lighting), [LightKind::Sun, LightKind::Fill, LightKind::Lamp].map(|kind| kind as u32));
    assert_eq!(lighting.ambient, Vec3::new(0.1, 0.2, 0.3));
    let sun = lighting.lights[0];
    assert_eq!((sun.color.w, sun.attenuation.x), (1.0, 1.0));
    assert!(sun.color.x > 0.0 && sun.direction.y < -0.99);
    assert_eq!(lighting.lights[2].position.w, 225.0);
    assert_eq!(lighting.lights[2].attenuation.y, 0.0);
}

#[test]
fn a_roof_takes_the_sun_the_sky_and_the_lamps_above_it() {
    let environment = environment(vec![lamp(Vector::new(0.0, 0.0, 200.0)), lamp(Vector::new(0.0, 0.0, 50.0))]);
    let lighting = view_model_lighting(&environment, &MapLights::new(&environment), &level(vec![roof()]), Vec3::ZERO, Vector::ZERO, 0.0);
    assert_eq!(kinds(&lighting), [LightKind::Sun, LightKind::Lamp].map(|kind| kind as u32));
    assert_eq!((lighting.lights[0].color.w, lighting.lights[0].attenuation.x), (0.0, 0.0));
    assert_eq!(lighting.lights[1].position.y, 50.0);
}

#[test]
fn a_spot_lamp_carries_its_cone() {
    let spot = MeshLight { effect: LightEffect::Spotlight, cone: 64, rotation: DOWN, ..lamp(Vector::new(0.0, 0.0, 50.0)) };
    let environment = environment(vec![spot]);
    let lighting = view_model_lighting(&environment, &MapLights::new(&environment), &level(Vec::new()), Vec3::ZERO, Vector::ZERO, 0.0);
    let lamp = lighting.lights[1];
    assert_eq!((lamp.attenuation.x, lamp.attenuation.y), (0.75, 1.0));
    assert!(lamp.direction.y < -0.99);
}

#[test]
fn an_open_level_lets_all_the_sun_through() {
    assert_eq!(sun_share(&level(Vec::new()), Vector::ZERO, Vector::new(0.3, 0.2, 1.0)), 1.0);
}
