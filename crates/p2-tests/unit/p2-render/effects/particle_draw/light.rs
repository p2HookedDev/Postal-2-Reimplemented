use super::*;

#[test]
fn a_lamps_sum_is_taken_again_after_30_frames_or_16_units() {
    let mut light = ActorLight::default();
    assert!(light.due(Vec3::ZERO), "never summed");
    (light.lamp_at, light.lamp_age) = (Vec3::ZERO, 0);
    let near = Vec3::new(LAMP_RECHECK_UNITS, 0.0, 0.0);
    for _ in 1..LAMP_RECHECK_FRAMES {
        light.lamp_age += 1;
        assert!(!light.due(near), "{}", light.lamp_age);
    }
    light.lamp_age += 1;
    assert!(light.due(Vec3::ZERO));
    light.lamp_age = 1;
    assert!(light.due(Vec3::new(LAMP_RECHECK_UNITS + 0.1, 0.0, 0.0)));
}
