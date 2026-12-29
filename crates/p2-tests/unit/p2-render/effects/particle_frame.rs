use super::*;

#[test]
fn the_nearest_discs_are_kept_nearest_first() {
    let disc = |x: f32| Vec4::new(x, 0.0, 0.0, 10.0);
    assert_eq!(nearest_discs(vec![disc(50.0), disc(-5.0), disc(20.0)], Vec3::ZERO, 2), [disc(-5.0), disc(20.0)]);
    assert_eq!(nearest_discs(Vec::new(), Vec3::ZERO, 2), []);
}
