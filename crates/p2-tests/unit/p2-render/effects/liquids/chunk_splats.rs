use super::*;
use crate::effects::decal_tag::{DRY_SHIFT, FADE_SHIFT};

const TAG: u32 = SPLAT_TAG | 2;

#[test]
fn a_landing_on_a_splats_body_grows_it_and_one_off_its_plane_or_body_lays_another() {
    let mut splats = ChunkSplats::default();
    assert!(matches!(splats.land(Vec3::ZERO, Vec3::Y, 6.0, TAG), Landed::New));
    let first = splats.list[0];
    assert!(first.radius == radius_of(6.0) && first.across.dot(Vec3::Y).abs() < 1e-5 && (first.across.length() - 1.0).abs() < 1e-5);
    splats.list[0].age = 50.0;
    assert!(matches!(splats.land(Vec3::new(2.0, 1.0, 0.0), Vec3::Y, 6.0, TAG), Landed::Grew(0)));
    let grown = splats.list[0];
    assert!(grown.at.distance(Vec3::X) < 1e-5 && grown.volume == 12.0 && grown.radius > first.radius && grown.age == 0.0, "{grown:?}");
    assert!(matches!(splats.land(Vec3::new(0.0, 5.0, 0.0), Vec3::Y, 6.0, TAG), Landed::New), "off its plane");
    assert!(matches!(splats.land(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, 6.0, TAG), Landed::New), "outside its body");
    assert!(matches!(splats.land(Vec3::new(1.0, 0.0, 0.0), Vec3::X, 6.0, TAG), Landed::New), "a wall meeting the floor");
    assert_eq!(splats.list.len(), 4);
}

#[test]
fn a_splat_keeps_between_four_and_sixteen_units_and_never_shrinks() {
    assert_eq!((radius_of(0.01), radius_of(1e6)), (RADIUS[0], RADIUS[1]));
    let mut splat = Splat { decal: Entity::PLACEHOLDER, at: Vec3::ZERO, normal: Vec3::Y, across: Vec3::X, volume: 1e6, radius: RADIUS[1], tag: TAG, age: 0.0 };
    splat.grow(Vec3::ZERO, 0.01);
    assert_eq!(splat.radius, RADIUS[1]);
}

#[test]
fn a_splat_lies_on_its_face_and_reaches_its_radius() {
    let splat = Splat { decal: Entity::PLACEHOLDER, at: Vec3::new(1.0, 2.0, 3.0), normal: Vec3::NEG_X, across: Vec3::Y, volume: 6.0, radius: 5.0, tag: TAG, age: 0.0 };
    let transform = splat.transform(Vec3::new(10.0, 0.0, 0.0));
    assert_eq!(transform.translation, Vec3::new(11.0, 2.0, 3.0));
    assert!((transform.rotation * Vec3::Z).abs_diff_eq(Vec3::NEG_X, 1e-5) && (transform.rotation * Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));
    assert_eq!(transform.scale, Vec3::new(10.0, 10.0, DECAL_DEPTH));
}

#[test]
fn a_splat_dries_by_a_minute_fades_over_its_last_half_minute_and_ends() {
    let tag_at = |age: f32| aged_tag(TAG, 1.0, (age - (LIFE - FADE)) / FADE, Some(age));
    let dry = |age: f32| tag_at(age) >> DRY_SHIFT & 0xf;
    let fade = |age: f32| tag_at(age) >> FADE_SHIFT & 0x1f;
    assert!(dry(0.0) == 0 && dry(20.0) < 15 && dry(60.0) >= 14, "{} {}", dry(20.0), dry(60.0));
    assert!(fade(LIFE - FADE) == 0 && fade(LIFE - FADE / 2.0) > 10 && fade(LIFE) == 31);
    let mut splats = ChunkSplats::default();
    splats.land(Vec3::ZERO, Vec3::Y, 6.0, TAG);
    assert!(splats.age(LIFE - 1.0, LIFE).is_empty() && splats.age(1.0, LIFE) == [Entity::PLACEHOLDER] && splats.list.is_empty());
}
