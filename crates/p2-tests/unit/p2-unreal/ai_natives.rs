use super::*;

#[test]
fn rotator_vector_axes() {
    let forward = Rotator::ZERO.vector();
    assert!((forward.x - 1.0).abs() < 1e-5);
    let left = Rotator::new(0, 16384, 0).vector();
    assert!((left.y - 1.0).abs() < 1e-5);
    let up = Rotator::new(16384, 0, 0).vector();
    assert!((up.z - 1.0).abs() < 1e-5);
}

#[test]
fn cross_of_axes() {
    assert_eq!(Vector::new(1.0, 0.0, 0.0).cross(Vector::new(0.0, 1.0, 0.0)), Vector::new(0.0, 0.0, 1.0));
}
