use super::*;

#[test]
fn upright_rotation_has_pitch_minus_one() {
    assert_eq!(Vector::new(0.0, 0.0, 1.0).rotation(), Rotator::new(16383, 0, 0));
}

#[test]
fn range_vector_draws_z_first() {
    let mut a = SRand::new(7);
    let scale = srand_vector(&mut a, &[[1.0, 1.0], [2.0, 2.0], [0.0, 1.0]]);
    let mut b = SRand::new(7);
    let r = b.frand();
    assert_eq!(scale, [1.0, 2.0, 1.0 - r]);
}
