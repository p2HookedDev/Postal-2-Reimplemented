use super::*;

#[test]
fn the_fixture_comes_before_the_corona_and_the_radius() {
    assert_eq!(lamp_size(1000.0, Some(640.0), Some(24.0)), 24.0);
    assert_eq!(lamp_size(1000.0, Some(640.0), None), 32.0);
    assert_eq!(lamp_size(1000.0, None, None), 80.0);
    assert_eq!(lamp_size(1000.0, Some(0.0), Some(0.0)), 80.0);
}

#[test]
fn without_a_corona_the_size_is_exactly_the_radius_share_the_shader_falls_back_to() {
    for radius in (0..=4000).map(|step| step as f32 * 2.5) {
        assert_eq!(lamp_size(radius, Some(0.0), None), radius * LAMP_SOURCE_SHARE, "{radius}");
    }
}

#[test]
fn a_size_stays_within_a_share_of_the_radius() {
    assert_eq!(lamp_size(100.0, None, Some(500.0)), 25.0);
    assert_eq!(lamp_size(-5.0, None, None), 0.0);
}

#[test]
fn a_shadow_comes_from_the_fixture_else_the_corona_else_a_fill_share_else_a_bulb() {
    assert_eq!(shadow_size(8025.0, 20.0, 409.6, Some(40.0)), 40.0);
    assert_eq!(shadow_size(8025.0, 20.0, 409.6, None), 409.6 * CORONA_SHARE);
    assert_eq!(shadow_size(8025.0, 20.0, 0.0, None), 8025.0 * LAMP_SOURCE_SHARE, "a wide dim fill lamp");
    assert_eq!(shadow_size(8025.0, 445.0, 0.0, None), BULB_SIZE, "wide but bright");
    assert_eq!(shadow_size(875.0, 20.0, 0.0, None), BULB_SIZE, "dim but small");
    assert_eq!(shadow_size(20.0, 20.0, 0.0, None), 5.0, "never past a quarter of the radius");
}

#[test]
fn only_a_small_mesh_is_a_fixture() {
    let triangle = |far: f32| [[[0.0, 0.0, 0.0], [far, 16.0, 0.0], [0.0, 0.0, 8.0]]];
    assert_eq!(fixture_box(&triangle(64.0)), Some([[0.0; 3], [64.0, 16.0, 8.0]]));
    assert_eq!(fixture_box(&triangle(400.0)), None, "a duct or a pole");
    assert_eq!(fixture_box(&[]), None);
}

#[test]
fn a_lamp_takes_the_nearest_fixture_within_a_few_units() {
    let fixtures = [[[0.0, 0.0, 0.0], [64.0, 16.0, 8.0]], [[100.0, 0.0, 0.0], [110.0, 10.0, 10.0]], [[-2.0, -2.0, -2.0], [70.0, 20.0, 10.0]]];
    assert_eq!(fixture_of([32.0, 8.0, 4.0], &fixtures), Some((0, 40.0)), "inside two boxes: the smaller");
    assert_eq!(fixture_of([105.0, 5.0, 15.0], &fixtures), Some((1, 10.0)), "five units above its box");
    assert_eq!(fixture_of([105.0, 5.0, 30.0], &fixtures), None);
}

#[test]
fn the_lamps_of_one_fixture_cast_from_the_brightest_as_far_as_the_widest() {
    let lamps = [
        ([0.0, 0.0, 0.0], 20.0, Some(7)),
        ([30.0, 0.0, 0.0], 445.0, Some(7)),
        ([60.0, 0.0, 0.0], 30.0, Some(7)),
        ([10.0, 0.0, 0.0], 50.0, Some(8)),
        ([5.0, 0.0, 0.0], 50.0, None),
        ([500.0, 0.0, 0.0], 50.0, Some(7)),
    ];
    let owners = shadow_owners(&lamps);
    assert_eq!(owners, [1, 1, 1, 3, 4, 5], "one fixture's lamps join its brightest; another fixture, none or a far lamp keep their own");
    assert_eq!(shadow_reaches(&[8025.0, 875.0, 8025.0, 100.0, 100.0, 100.0], &owners), [8025.0, 8025.0, 8025.0, 100.0, 100.0, 100.0]);
}
