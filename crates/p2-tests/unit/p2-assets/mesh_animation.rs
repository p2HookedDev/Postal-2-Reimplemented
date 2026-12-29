use super::*;

fn track() -> AnalogTrack {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    AnalogTrack {
        flags: 0,
        rotations: vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, half, half]],
        positions: vec![[0.0; 3], [10.0, 0.0, 0.0]],
        times: vec![0.0, 2.0],
        times_sorted: true,
    }
}

#[test]
fn bisection_matches_the_scan() {
    let mut sorted = track();
    sorted.times = vec![0.0, 1.0, 1.0, 3.0];
    sorted.rotations = vec![[0.0, 0.0, 0.0, 1.0]; 4];
    sorted.positions = vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]];
    let mut scanned = sorted.clone();
    scanned.times_sorted = false;
    for time in [0.0, 0.5, 1.0, 2.0, 3.0, 3.5] {
        assert_eq!(sorted.sample(4.0, time), scanned.sample(4.0, time), "{time}");
    }
}

#[test]
fn samples_between_keys() {
    let (q, p) = track().sample(4.0, 1.0);
    assert!((p[0] - 5.0).abs() < 1e-5);
    let angle = 2.0 * q[3].acos();
    assert!((angle - std::f32::consts::FRAC_PI_4).abs() < 1e-3, "{angle}");
    assert!((dot(q, q) - 1.0).abs() < 1e-5);
}

#[test]
fn wraps_into_first_key() {
    let (_, p) = track().sample(4.0, 3.0);
    assert!((p[0] - 5.0).abs() < 1e-5);
    let (q, p) = track().sample(4.0, 0.0);
    assert_eq!((q, p), ([0.0, 0.0, 0.0, 1.0], [0.0; 3]));
}

#[test]
fn constant_position_key() {
    let mut t = track();
    t.positions.truncate(1);
    assert_eq!(t.sample(4.0, 1.0).1, [0.0; 3]);
}
