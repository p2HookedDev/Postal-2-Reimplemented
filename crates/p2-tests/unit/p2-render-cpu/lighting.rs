use super::*;

fn static_mesh_colors(
    mesh: &StaticMesh,
    instance: Option<&StaticMeshInstance>,
    lights: &[Option<MeshLight>],
    placement: &MeshPlacement,
    level_brightness: f32,
    ambient: [f32; 3],
    hardware: &[HardwareLight],
) -> Vec<[u8; 4]> {
    let ambient = hardware_ambient(ambient);
    static_mesh_light(mesh, instance, lights, placement, level_brightness, hardware).iter().map(|vertex| vertex.with_ambient(ambient)).collect()
}

#[test]
fn hsv_white_and_red() {
    let full = 1.4 * 0.7 / (0.01 + 1.4f32.sqrt());
    let white = hsv_color(0, 255, 255);
    assert!(white.iter().all(|&c| (c - full).abs() < 1e-6), "{white:?}");
    let red = hsv_color(0, 0, 255);
    assert!((red[0] - full).abs() < 1e-6 && red[1] == 0.0 && red[2] == 0.0, "{red:?}");
    assert_eq!(hsv_color(0, 255, 0), [0.0; 3]);
}

#[test]
fn full_glow_pulses_with_level_time() {
    let quarter = std::f32::consts::FRAC_PI_6;
    for (time, expected) in [(0.0, 0.1), (quarter, 0.25), (3.0 * quarter, -0.05), (1.0, 0.1 + 0.15 * 3.0f32.sin())] {
        assert!((ambient_glow(255, time) - expected).abs() < 1e-6, "{time}");
    }
    assert_eq!(ambient_glow(51, 7.0), 0.2);
    assert_eq!(actor_ambient([0.25, 0.5, 0.75], 0.25), [0.5, 0.75, 1.0]);
}

#[test]
fn point_light_falloff() {
    let light = MeshLight { location: [0.0, 0.0, 100.0].into(), radius: 7.0, ..MeshLight::default() };
    assert_eq!(light.world_radius(), 200.0);
    let up = light.sample_intensity([0.0; 3].into(), [0.0, 0.0, 1.0].into());
    assert!((up - 1.0).abs() < 1e-5, "{up}");
    assert_eq!(light.sample_intensity([0.0; 3].into(), [0.0, 0.0, -1.0].into()), 0.0);
    assert_eq!(light.sample_intensity([0.0, 0.0, -150.0].into(), [0.0, 0.0, 1.0].into()), 0.0);
}

#[test]
fn the_dynamic_light_shader_computes_the_retail_falloff() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/dynamic_light.wesl"));
    assert!(shader.contains("return 2.0 * facing / max(distance, 1e-6) * (2.0 * a * a * a - 3.0 * a * a + 1.0);"));
    let light = MeshLight { radius: 7.0, ..MeshLight::default() };
    let radius = light.world_radius();
    let normal = Vector::new(-0.6, 0.8, 0.0);
    for step in 1..10 {
        let position = light.location + Vector::new(radius * step as f32 / 10.0, 0.0, 0.0);
        let to_light = light.location - position;
        let (distance, facing) = (to_light.dot(to_light).sqrt(), to_light.dot(normal));
        let a = distance / radius;
        let on_gpu = 2.0 * facing / distance.max(1e-6) * (2.0 * a * a * a - 3.0 * a * a + 1.0);
        let cpu = light.sample_intensity(position, normal);
        assert!((cpu - on_gpu).abs() < 1e-5, "{distance}: {cpu} {on_gpu}");
    }
}

#[test]
fn sloped_mesh_lighting_agrees_with_the_transformed_face() {
    let mesh = StaticMesh {
        positions: vec![[0.0; 3], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]],
        normals: vec![[-1.0, -1.0, 1.0]; 3],
        ..Default::default()
    };
    for (scale, winding) in [
        ([2.0, 3.0, 0.5], 1.0), ([-2.0, 3.0, 0.5], -1.0), ([-2.0, -3.0, 0.5], 1.0),
        ([2.0, 3.0, 0.0], 1.0), ([0.0, 3.0, 0.0], 1.0),
    ] {
        let placement = MeshPlacement {
            location: [10.0, 20.0, 30.0].into(), rotation: [0, 16384, 0].into(),
            scale: scale.into(), pre_pivot: [1.0, 2.0, 0.0].into(),
        };
        let vertices = placement.world_vertices(&mesh);
        let edge = |i: usize| vertices[i].0 - vertices[0].0;
        let expected = edge(1).cross(edge(2)).safe_normal() * winding;
        for (_, normal) in vertices {
            assert!((normal - expected).size() < 1e-5, "{scale:?}: {normal:?} vs {expected:?}");
        }
    }
}

#[test]
fn lighting_follows_visibility_bits() {
    let mesh = StaticMesh {
        physics_props: 0,
        sections: Vec::new(),
        positions: vec![[0.0; 3], [0.0; 3]],
        normals: vec![[0.0, 0.0, 1.0]; 2],
        colors: vec![[255, 255, 255, 128]; 2],
        use_vertex_color: false,
        uvs: Vec::new(),
        indices: Vec::new(),
        ..StaticMesh::default()
    };
    let light = MeshLight { location: [0.0, 0.0, 100.0].into(), radius: 7.0, brightness: 255.0, ..MeshLight::default() };
    let info = |actor| p2_assets::StaticMeshLight { actor, visibility: vec![0b01], applied: false };
    let instance = StaticMeshInstance { colors: vec![[0; 4]; 2], lights: vec![info(1), info(2)] };
    let placement = MeshPlacement { location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into() };
    assert!(needs_relight(&instance, &[Some(light), None]));
    let colors = static_mesh_lighting(&mesh, &instance, &[Some(light), None], &placement.world_vertices(&mesh), 1.0);
    assert_eq!(colors, [[104, 104, 104, 128], [0, 0, 0, 128]]);
    let ambient = [0.2, 0.1, 0.0];
    let hardware = HardwareLight::new(&light, 1.0, [0.0; 3].into(), 50.0).unwrap();
    let drawn = static_mesh_colors(&mesh, Some(&instance), &[Some(light), None], &placement, 1.0, ambient, &[hardware]);
    assert_eq!(drawn, [[129, 116, 104, 128], [25, 12, 0, 128]]);
    let unfit = StaticMeshInstance { colors: vec![[0; 4]; 3], ..instance };
    let drawn = static_mesh_colors(&mesh, Some(&unfit), &[Some(light), None], &placement, 1.0, ambient, &[]);
    assert_eq!(drawn, [[25, 12, 0, 255]; 2]);
    assert_eq!(static_mesh_colors(&mesh, None, &[], &placement, 1.0, ambient, &[]), drawn);
    let lit = static_mesh_colors(&mesh, None, &[], &placement, 1.0, ambient, &[hardware]);
    let expected = (hardware.sample([0.0; 3].into(), [0.0, 0.0, 1.0].into())[0] * 255.0 + 25.5).floor();
    assert_eq!(f32::from(lit[0][0]), expected, "{lit:?}");
    assert!(lit[0][0] > 100, "{lit:?}");
}

#[test]
fn a_changed_light_leaves_the_saved_colours_for_a_hardware_light() {
    let mesh = StaticMesh { positions: vec![[0.0; 3]], normals: vec![[0.0, 0.0, 1.0]], colors: vec![[255; 4]], ..StaticMesh::default() };
    let light = MeshLight { location: [0.0, 0.0, 100.0].into(), radius: 7.0, brightness: 255.0, changed: true, ..MeshLight::default() };
    let applied = |applied| p2_assets::StaticMeshLight { actor: 1, visibility: vec![0b1], applied };
    let instance = StaticMeshInstance { colors: vec![[40, 40, 40, 255]], lights: vec![applied(true)] };
    let placement = MeshPlacement { location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into() };
    assert!(needs_relight(&instance, &[Some(light)]));
    assert_eq!(static_mesh_lighting(&mesh, &instance, &[Some(light)], &placement.world_vertices(&mesh), 1.0)[0][..3], [0, 0, 0]);
    let hardware = HardwareLight::new(&light, 1.0, [0.0; 3].into(), 50.0).unwrap();
    assert!(!hardware.bakes);
    assert!(static_mesh_light(&mesh, Some(&instance), &[Some(light)], &placement, 1.0, &[hardware])[0].rest[0] > 50.0);
    assert!(!needs_relight(&instance, &[Some(MeshLight { changed: false, ..light })]));
}

#[test]
fn hardware_lights_like_the_driver() {
    let light = MeshLight { location: [0.0, 0.0, 100.0].into(), radius: 7.0, brightness: 255.0, ..MeshLight::default() };
    let hardware = HardwareLight::new(&light, 1.0, [0.0; 3].into(), 50.0).unwrap();
    let full = hsv_color(0, 255, 255)[0];
    let near = hardware.sample([0.0, 0.0, 49.0].into(), [0.0, 0.0, 1.0].into())[0];
    assert!((near - 0.5 * full * radial_falloff(51.0, 200.0)).abs() < 1e-4, "{near}");
    let far = hardware.sample([0.0, 0.0, -40.0].into(), [0.0, 0.0, 1.0].into())[0];
    assert!(far > 0.0 && far < near, "{far} {near}");
    assert_eq!(hardware.sample([0.0, 0.0, -150.0].into(), [0.0, 0.0, 1.0].into()), [0.0; 3]);
    assert_eq!(hardware.sample([0.0; 3].into(), [0.0, 0.0, -1.0].into()), [0.0; 3]);
    let side = hardware.sample([0.0; 3].into(), [1.0, 0.0, 0.0].into());
    assert_eq!(side, [0.0; 3]);
    let spot = MeshLight { effect: LightEffect::Spotlight, rotation: [-16384, 0, 0].into(), ..light };
    let spot = HardwareLight::new(&spot, 1.0, [0.0; 3].into(), 50.0).unwrap();
    let below = spot.sample([0.0; 3].into(), [0.0, 0.0, 1.0].into())[0];
    assert!((below / (0.1 * full) - hardware.sample([0.0; 3].into(), [0.0, 0.0, 1.0].into())[0] / (0.5 * full)).abs() < 1e-4, "{below}");
    assert_eq!(spot.sample([150.0, 0.0, 0.0].into(), [0.0, 0.0, 1.0].into()), [0.0; 3]);
    let sun = MeshLight { effect: LightEffect::Sunlight, rotation: [-16384, 0, 0].into(), ..light };
    let sun = HardwareLight::new(&sun, 1.0, [0.0; 3].into(), 50.0).unwrap();
    assert!((sun.sample([5000.0, 0.0, 0.0].into(), [0.0, 0.0, 1.0].into())[0] - 0.875 * full).abs() < 1e-4);
}

#[test]
fn light_type_scales() {
    assert_eq!(light_type_scale(LightType::Steady, 32, 0, 12.3, 0.0, false), 1.0);
    assert_eq!(light_type_scale(LightType::None, 32, 0, 0.0, 0.0, false), 0.0);
    assert_eq!(light_type_scale(LightType::BackdropLight, 32, 0, 0.0, 0.0, false), 0.0);
    assert!((light_type_scale(LightType::Pulse, 32, 0, 0.0, 0.0, false) - 0.6).abs() < 1e-6);
    assert!((light_type_scale(LightType::SubtlePulse, 32, 0, 0.0, 0.0, false) - 0.9).abs() < 1e-6);
    assert!((light_type_scale(LightType::Pulse, 32, 64, 0.0, 0.0, false) - 0.99).abs() < 1e-6);
    assert!((light_type_scale(LightType::SubtlePulse, 32, 192, 0.0, 0.0, false) - 0.81).abs() < 1e-6);
    assert!((light_type_scale(LightType::Pulse, 35, 0, 0.25, 0.0, false) - 0.99).abs() < 1e-5);
    assert_eq!(light_type_scale(LightType::Pulse, 0, 0, 1.0 / 35.0, 0.0, false), light_type_scale(LightType::Pulse, 1, 0, 1.0 / 35.0, 0.0, false));
    assert_eq!(light_type_scale(LightType::Blink, 0, 1, 0.0, 0.0, false), 1.0);
    assert_eq!(pulse_angle(1.0 / 65536.0, 1, 0), 35);
    assert_eq!(light_type_scale(LightType::Blink, 0, 0, 1.0 / 65536.0, 0.0, false), 0.0);
    assert_eq!(light_type_scale(LightType::Blink, 0, 0, 2.0 / 65536.0, 0.0, false), 1.0);
    assert_eq!(light_type_scale(LightType::Flicker, 32, 0, 0.0, 0.49, false), 0.0);
    assert_eq!(light_type_scale(LightType::Flicker, 32, 0, 0.0, 0.75, false), 0.75);
    assert_eq!(light_type_scale(LightType::Strobe, 32, 0, 0.0, 0.0, true), 0.0);
    assert_eq!(light_type_scale(LightType::Strobe, 32, 0, 0.0, 0.0, false), 1.0);
    assert_eq!(truncate(3e9), i32::MIN);
    assert_eq!(p2_math::table_sin(i32::MIN), 0.0);
}

#[test]
fn clock_animates_lights() {
    let mut clock = LightClock::default();
    let strobe = MeshLight { light_type: LightType::Strobe, brightness: 255.0, ..MeshLight::default() };
    assert_eq!(clock.animate(strobe, 0.1).intensity, 0.0);
    assert_eq!(clock.animate(strobe, 0.1).intensity, 0.0);
    assert_eq!(clock.animate(strobe, 0.2).intensity, 1.0);
    let steady = clock.animate(MeshLight::default(), 0.3);
    assert_eq!(steady.intensity, 1.0);
    let mut rng = Rng::new(1);
    let flicker = MeshLight { light_type: LightType::Flicker, ..MeshLight::default() };
    let expected = light_type_scale(LightType::Flicker, 32, 0, 0.0, rng.frand(), false);
    let lit = clock.animate(flicker, 0.3);
    assert_eq!(lit.intensity, expected);
    assert_eq!(lit.world_radius(), flicker.world_radius());
    let pulse = clock.animate(MeshLight { light_type: LightType::Pulse, phase: 64, ..MeshLight::default() }, 0.0);
    let [r, ..] = pulse.color(1.0);
    assert!((r - MeshLight::default().color(1.0)[0] * 0.99).abs() < 1e-5, "{r}");
}
