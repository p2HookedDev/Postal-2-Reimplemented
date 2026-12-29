use super::*;

#[test]
fn bezier_with_third_points_is_a_straight_even_line() {
    let (p0, p3) = ([0.0, 0.0, 0.0], [300.0, 0.0, 0.0]);
    let (samples, length) = bezier([p0.into(), [100.0, 0.0, 0.0].into(), [200.0, 0.0, 0.0].into(), p3.into()], SAMPLES);
    assert_eq!(samples.len(), SAMPLES);
    assert_eq!(samples[0], p0.into());
    assert!((samples[SAMPLES - 1][0] - 300.0).abs() < 1e-3);
    assert!((samples[33][0] - 100.0).abs() < 1e-3);
    assert!((length - 300.0).abs() < 1e-2);
}

#[test]
fn rotation_truncates_without_wrapping() {
    assert_eq!(rotation([-1.0, 0.0, 0.0].into()), [0.0, 32767.0, 0.0]);
    let [pitch, yaw, _] = rotation([1.0, -1.0, -1.0].into());
    assert!(pitch < 0.0 && yaw == -8191.0);
}

#[test]
fn progress_clamps_like_the_engine() {
    assert_eq!(progress(f32::NAN), MIN_PCT);
    assert_eq!(progress(-1.0), MIN_PCT);
    assert_eq!(progress(2.0), 1.0);
    assert_eq!(progress(0.5), 0.5);
}
