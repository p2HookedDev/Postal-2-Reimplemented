use super::*;

#[test]
fn the_sun_is_placed_on_the_screen_and_fades_as_the_view_turns_away() {
    let clip_from_world = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 0.0, -1.0), Vec4::new(0.0, 0.0, 0.1, 0.0));
    let (at, facing) = sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::NEG_Z).expect("the sun ahead");
    assert_eq!((at, facing), (Vec2::splat(0.5), 1.0));
    let up_right = Vec3::new(0.3, 0.3, -1.0).normalize();
    let (at, _) = sun_on_screen(clip_from_world, Vec3::NEG_Z, up_right).expect("the sun up and to the right");
    assert!(at.x > 0.5 && at.y < 0.5, "{at}");
    assert_eq!(sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::Z), None);
    assert_eq!(sun_on_screen(clip_from_world, Vec3::NEG_Z, Vec3::new(1.0, 0.0, -0.05).normalize()), None);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(ToneEffects as "Post" in FILE, { sun, tint, grade, lens, balance });
}
