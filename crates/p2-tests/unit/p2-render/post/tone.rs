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
fn sun_shafts_follow_sampleable_scene_depth_without_disabling_colour_grading() {
    use bevy::camera::{Camera3d, CameraProjection, PerspectiveProjection};
    use bevy::core_pipeline::prepass::DepthPrepass;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ecs::world::World;
    use bevy::math::Quat;
    use bevy::render::view::Msaa;
    use bevy::transform::components::Transform;
    use p2_host::settings::{MODERN_GOD_RAYS, MODERN_GRAPHICS};

    let mut world = World::new();
    world.insert_resource(Settings::read(|key| match key {
        MODERN_GRAPHICS => "True".into(),
        MODERN_GOD_RAYS => "5".into(),
        _ => String::new(),
    }));
    let mut camera = Camera::default();
    camera.computed.clip_from_view = PerspectiveProjection::default().get_clip_from_view();
    let view = world.spawn((camera, Camera3d::default(), SceneView::default(), Msaa::Off)).id();
    let sun = Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::PI));
    world.spawn((SunShadow, DirectionalLight::default(), GlobalTransform::from(sun)));
    let update = |world: &mut World| {
        world.run_system_once(tag_pass_views).unwrap();
        world.run_system_once(follow_effects).unwrap();
        let tone = world.get::<ToneEffects>(view).unwrap();
        assert_eq!(world.get::<SunShafts>(view).is_some(), tone.sun.z > 0.0);
        (tone.sun.z, tone.grade)
    };
    let (rays, grade) = update(&mut world);
    assert_eq!(rays, 0.0);
    world.entity_mut(view).insert(DepthPrepass);
    assert_eq!(update(&mut world), (5.0 * RAYS_PER_LEVEL, grade));
    world.entity_mut(view).insert(Msaa::Sample4);
    assert_eq!(update(&mut world), (0.0, grade));
    world.entity_mut(view).insert(Msaa::Off);
    assert_eq!(update(&mut world), (5.0 * RAYS_PER_LEVEL, grade));
    world.entity_mut(view).remove::<DepthPrepass>();
    assert_eq!(update(&mut world), (0.0, grade));
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(ToneEffects as "Post" in FILE, { sun, tint, grade, lens, balance });
}
