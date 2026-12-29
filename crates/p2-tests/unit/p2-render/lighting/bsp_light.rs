use super::*;

#[test]
fn point_lights_carry_the_retail_colour_radius_and_effect() {
    let light = MeshLight { radius: 3.0, brightness: 255.0, dynamic: true, effect: LightEffect::NonIncidence, ..MeshLight::default() };
    let Some(BevyLight::Point(point)) = gpu_light(&light, 1.0) else { panic!("not a point light") };
    assert_eq!(point.range, 100.0);
    assert_eq!((point.radius, point.shadow_depth_bias), (0.0, 13.0));
    let [r, g, b] = light.color(1.0);
    assert_eq!(point.color, Color::LinearRgba(LinearRgba::rgb(r, g, b)));
    assert!(!point.shadow_maps_enabled);
}

#[test]
fn spot_effects_are_spot_lights_with_the_engine_cone_and_sunlight_is_left_out() {
    let light = |effect| MeshLight { effect, cone: 64, dynamic: true, ..MeshLight::default() };
    for effect in [LightEffect::StaticSpot, LightEffect::Spotlight] {
        let Some(BevyLight::Spot(spot)) = gpu_light(&light(effect), 1.0) else { panic!("not a spot light") };
        assert_eq!(spot.inner_angle, 0.0);
        assert!((spot.outer_angle.cos() - 0.75).abs() < 1e-6);
    }
    assert!(gpu_light(&light(LightEffect::Sunlight), 1.0).is_none());
}

#[test]
fn the_shaders_name_each_light_effect_by_its_retail_id() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/dynamic_light.wesl"));
    for (name, effect) in [("LE_NONE", LightEffect::None), ("LE_NON_INCIDENCE", LightEffect::NonIncidence), ("LE_CYLINDER", LightEffect::Cylinder)] {
        assert_eq!(crate::gpu::shaders::shader_const(shader, name), f64::from(effect as u8), "{name}");
    }
}
