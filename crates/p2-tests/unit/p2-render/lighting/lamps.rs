use super::*;
use super::bake::lamp_record;
use p2_render_cpu::LightEffect;
use crate::gpu::shaders::shader_const;

#[test]
fn the_lamp_sum_adds_the_lamps_in_range_by_their_falloff() {
    let placed = |color: Vec3, spot| Placed { number: 0, strength: color.element_sum(), color, falloff: LampFalloff { range: 100.0, spot } };
    let (red, blue, down) = (placed(Vec3::X, None), placed(Vec3::Z, None), placed(Vec3::Y, Some((Vec3::NEG_Y, 0.5))));
    let lamps = [(Vec3::ZERO, &red), (Vec3::new(500.0, 0.0, 0.0), &blue), (Vec3::new(0.0, 100.0, 0.0), &down)];
    let open = |_: Vec3| true;
    assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::ZERO, open), Vec3::X);
    let half = lamp_sum(lamps.iter().copied(), Vec3::new(50.0, 0.0, 0.0), open);
    assert!((half - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-6, "{half}");
    let under = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), open);
    assert!((under - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-6, "{under}");
    assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 0.0, 300.0), open), Vec3::ZERO);
    let walled = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), |at: Vec3| at != Vec3::ZERO);
    assert!((walled - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-6, "{walled}");
}

#[test]
fn a_lamp_falls_off_as_half_the_retail_point_light_curve() {
    let light = MeshLight { radius: 7.0, ..MeshLight::default() };
    let range = light.world_radius();
    for step in 1..10 {
        let distance = range * step as f32 / 10.0;
        let retail = light.sample_intensity(p2_math::Vector::new(distance, 0.0, 0.0), p2_math::Vector::new(-1.0, 0.0, 0.0));
        let lamp = LampFalloff { range, spot: None }.at_point(Vec3::new(distance, 0.0, 0.0));
        assert!((2.0 * lamp - retail).abs() < 1e-5, "{distance}: {lamp} {retail}");
    }
}

#[test]
fn a_spot_is_placed_looking_along_its_rotation_and_a_point_light_unturned() {
    let origin = Vec3::new(5.0, -2.0, 1.0);
    let point = MeshLight { location: p2_math::Vector::new(10.0, 20.0, 30.0), rotation: p2_math::Rotator { pitch: -8000, yaw: 12000, roll: 0 }, ..MeshLight::default() };
    let spot = MeshLight { effect: LightEffect::Spotlight, ..point };
    let at = Vec3::from(p2_bevy_assets::to_bevy(point.location)) + origin;
    assert_eq!(place(&point, origin), Transform::from_translation(at));
    let along = Vec3::from(p2_bevy_assets::to_bevy(spot.rotation.vector())).normalize();
    let placed = place(&spot, origin);
    assert!(placed.translation == at && placed.forward().as_vec3().distance(along) < 1e-5, "{placed:?}");
}

#[test]
fn a_box_as_small_as_a_point_gets_the_points_light_and_a_box_the_most_of_its_points() {
    let spot = LampFalloff { range: 500.0, spot: Some((Vec3::new(0.3, -0.9, 0.1).normalize(), 0.6)) };
    for falloff in [LampFalloff { spot: None, ..spot }, spot] {
        for point in [Vec3::new(40.0, -300.0, 20.0), Vec3::new(200.0, -100.0, -50.0), Vec3::new(0.0, 450.0, 0.0), Vec3::new(600.0, 0.0, 0.0)] {
            assert!((falloff.at_box(point, point) - falloff.at_point(point)).abs() < 1e-5, "{point}");
            let (low, high) = (point - Vec3::splat(30.0), point + Vec3::splat(30.0));
            let most = (0..27).map(|at| falloff.at_point(low + Vec3::new((at % 3) as f32, (at / 3 % 3) as f32, (at / 9) as f32) * 30.0)).fold(0.0, f32::max);
            assert!(falloff.at_box(low, high) >= most, "{point}");
        }
    }
    let down = LampFalloff { range: 1000.0, spot: Some((Vec3::NEG_Y, 0.8)) };
    let (low, high) = (Vec3::new(60.0, -120.0, -20.0), Vec3::new(140.0, -40.0, 20.0));
    assert!(down.at_point((low + high) * 0.5) == 0.0 && down.at_box(low, high) > 0.0, "the cone misses the box's middle but meets its edge");
}

#[test]
fn the_lamp_level_sets_the_atlas_side() {
    let table: Vec<u32> = (0..=4).map(atlas_side).collect();
    assert_eq!(table, [0, 4096, 4096, 8192, 8192]);
    assert_eq!(atlas_side(9), atlas_side(4));
}

#[test]
fn the_shader_reads_the_lamp_size_level_where_the_material_writes_it() {
    assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_loop.wesl")), "LAMP_SIZE_SHIFT"), f64::from(crate::world::material_class::LEVEL_SHIFT_LAMP_SIZE));
}

#[test]
fn a_lamps_record_holds_its_place_radius_and_colour() {
    let light = MeshLight { location: p2_math::Vector::new(100.0, 200.0, 300.0), radius: 64.0, ..MeshLight::default() };
    let record = lamp_record(&light, 1.0, Vec3::new(1.0, 2.0, 3.0), None);
    let at = Vec3::from(p2_bevy_assets::to_bevy(light.location)) + Vec3::new(1.0, 2.0, 3.0);
    assert_eq!((record.position, record.radius), (at, light.world_radius()));
    assert_eq!(record.color, Vec3::from(linear_light(light.color(1.0))));
    assert_eq!(record.source_size, light.world_radius() * crate::lighting::lamp_size::LAMP_SOURCE_SHARE);
    assert_eq!((record.spot_axis, record.spot_scale, record.spot_offset), (Vec3::ZERO, 0.0, 0.0));
    let crowned = lamp_record(&MeshLight { corona: 160.0, ..light }, 1.0, Vec3::ZERO, Some(30.0));
    assert_eq!(crowned.source_size, crate::lighting::lamp_size::lamp_size(light.world_radius(), Some(160.0), None));
    assert_eq!((record.shadow_size, crowned.shadow_size), (crate::lighting::lamp_size::shadow_size(light.world_radius(), light.brightness, 0.0, None), 30.0));
}

#[test]
fn a_spots_record_holds_its_direction_and_cone() {
    let light = MeshLight { effect: LightEffect::Spotlight, cone: 128, ..MeshLight::default() };
    let record = lamp_record(&light, 1.0, Vec3::ZERO, None);
    assert_eq!(record.radius, light.world_radius());
    let along = Vec3::from(p2_bevy_assets::to_bevy(light.rotation.vector())).normalize();
    assert!(record.spot_axis.distance(along) < 1e-5);
    assert!((record.spot_scale - 2.0).abs() < 1e-5 && (record.spot_offset + 1.0).abs() < 1e-5, "{} {}", record.spot_scale, record.spot_offset);
}

#[test]
fn suns_dynamic_and_special_lights_are_not_lamps() {
    assert!(is_lamp(&MeshLight::default()));
    assert!(!is_lamp(&MeshLight { dynamic: true, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { special_lit: true, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { effect: LightEffect::Sunlight, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { brightness: 0.0, ..MeshLight::default() }));
}
