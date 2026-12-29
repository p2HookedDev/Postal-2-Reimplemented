use super::*;

#[test]
fn turned_offsets_follow_the_rotation() {
    let swung = turned([0, 0, 0].into(), [0, 16384, 0].into(), [100.0, 0.0, 0.0].into());
    assert!(swung[0].abs() < 1e-3 && (swung[1] - 100.0).abs() < 1e-3, "{swung:?}");
    let kept = turned([0, 8000, 0].into(), [0, 8000, 0].into(), [30.0, -40.0, 5.0].into());
    assert!((0..3).all(|i| (kept[i] - [30.0, -40.0, 5.0][i]).abs() < 1e-3), "{kept:?}");
}
