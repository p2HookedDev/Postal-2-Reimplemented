use super::*;

fn lens() -> Lens {
    use bevy::camera::{CameraProjection, PerspectiveProjection};
    let projection = PerspectiveProjection { fov: std::f32::consts::FRAC_PI_2, aspect_ratio: 1.0, near: 0.1, ..Default::default() };
    Lens { view_from_world: Mat4::IDENTITY, clip_from_view: projection.get_clip_from_view() }
}

fn fire(at: Vec3) -> Source {
    Source { at, reach: 10.0, kind: FIRE, strength: 1.0, progress: 0.0 }
}

#[test]
fn a_source_ahead_lands_on_the_screen_smaller_with_distance() {
    let (near, _) = lens().place(&fire(Vec3::new(0.0, 0.0, -50.0))).expect("ahead");
    let (far, _) = lens().place(&fire(Vec3::new(0.0, 0.0, -100.0))).expect("ahead");
    assert!((near.truncate().truncate() - bevy::math::Vec2::splat(0.5)).length() < 1e-5);
    assert!((near.z - 2.0 * far.z).abs() < 1e-5);
    assert!(near.w > far.w, "reverse depth: the nearer side is larger");
}

#[test]
fn sources_behind_or_far_aside_are_left_out_and_the_nearest_come_first() {
    assert!(lens().place(&fire(Vec3::new(0.0, 0.0, 50.0))).is_none());
    assert!(lens().place(&fire(Vec3::new(500.0, 0.0, -50.0))).is_none());
    let sources: Vec<Source> = (1..=SOURCES + 2).rev().map(|step| fire(Vec3::new(0.0, 0.0, -20.0 * step as f32))).collect();
    let shown = heat(&lens(), &sources, 0.0, 1.0).expect("sources ahead");
    assert_eq!(shown.look.y, SOURCES as f32);
    assert!(shown.places[0].z > shown.places[SOURCES - 1].z);
    assert!(heat(&lens(), &[], 0.0, 1.0).is_none());
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SceneHeat as "Heat" in FILE, { look, places, kinds });
}
