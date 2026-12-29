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
fn heat_follows_the_active_camera_and_its_depth_in_the_same_frame() {
    use bevy::camera::Camera3d;
    use bevy::core_pipeline::prepass::DepthPrepass;
    use bevy::render::view::Msaa;
    use crate::world::frame_facts::GlowSource;
    use p2_host::settings::{MODERN_FIRE_LIGHT, MODERN_GRAPHICS};

    let mut app = App::new();
    let fire = GlowSource { location: [0.0, -200.0, 0.0].into(), kind: Glow::Fire { life_left: 4.0 } };
    app.insert_resource(FrameFacts { glows: vec![fire], ..Default::default() });
    app.insert_resource(Settings::read(|key| match key {
        MODERN_GRAPHICS => "True".into(),
        MODERN_FIRE_LIGHT => "1".into(),
        _ => String::new(),
    }));
    app.add_systems(PostUpdate, (follow_heat.after(tag_pass_views), tag_pass_views));
    let mut camera = Camera::default();
    camera.computed.clip_from_view = lens().clip_from_view;
    let view = app.world_mut().spawn((SceneView::default(), camera, Camera3d::default(), Msaa::Off, DepthPrepass)).id();
    for active in [true, false, true] {
        app.world_mut().get_mut::<Camera>(view).unwrap().is_active = active;
        app.update();
        assert_eq!(app.world().get::<SceneHeat>(view).is_some(), active);
    }
    app.world_mut().entity_mut(view).remove::<DepthPrepass>();
    app.update();
    assert!(app.world().get::<SceneHeat>(view).is_none());
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SceneHeat as "Heat" in FILE, { look, places, kinds });
}
