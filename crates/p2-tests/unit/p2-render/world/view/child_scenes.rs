use super::*;

fn frame(origin: [f32; 3], x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> [Vector; 4] {
    [origin.into(), x.into(), y.into(), z.into()]
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-3
}

fn scene(through: Through) -> ChildScene {
    ChildScene { through, zone: 1, far_zone: 2, min: Vec3::ZERO, max: Vec3::ZERO, points: Vec::new(), material: Handle::default() }
}

#[test]
fn a_pooled_mirror_stops_on_a_hidden_main_camera_or_lost_surface() {
    let mut app = App::new();
    app.init_resource::<ShownScene>().init_resource::<ChildSight>().init_resource::<Assets<Image>>()
        .insert_resource(MainView { viewport: Some((UVec2::ZERO, UVec2::new(800, 600))), ..Default::default() })
        .add_systems(Update, aim_child_cameras);
    let eye = app.world_mut().spawn((SceneView::default(), Camera3d::default(), Transform::from_xyz(0.0, 0.0, 100.0), RenderLayers::default(), DistanceFog::default())).id();
    let mirror = app.world_mut().spawn((scene(Through::Mirror { normal: Vector::new(0.0, 1.0, 0.0), d: 0.0 }), Visibility::default())).id();
    let camera = app.world_mut().spawn(child_camera(Handle::default())).id();
    app.insert_resource(ChildCameras(vec![camera]));
    app.world_mut().resource_mut::<ChildSight>().0.push(mirror);
    let active = |app: &App| app.world().get::<Camera>(camera).unwrap().is_active;
    app.update();
    assert!(active(&app));
    app.world_mut().get_mut::<Camera>(eye).unwrap().is_active = false;
    app.update();
    assert!(!active(&app));
    assert_eq!(*app.world().get::<Visibility>(mirror).unwrap(), Visibility::Hidden);
    app.world_mut().get_mut::<Camera>(eye).unwrap().is_active = true;
    app.update();
    assert!(active(&app));
    app.world_mut().entity_mut(mirror).despawn();
    app.update();
    assert!(!active(&app));
}

#[test]
fn the_surface_rectangle_draws_its_pixels_where_the_full_view_would() {
    use bevy::camera::CameraProjection;
    let size = UVec2::new(1600, 900);
    let lens = PerspectiveProjection { fov: 1.2, aspect_ratio: 16.0 / 9.0, near: 1.0, ..Default::default() };
    let eye = Transform::from_xyz(3.0, 1.0, 2.0).looking_to(Vec3::new(0.2, -0.1, -1.0), Vec3::Y);
    let points = [[-2.0, 0.0, -20.0], [3.0, 0.5, -25.0], [0.5, 4.0, -18.0]].map(Vec3::from);
    let (at, part) = screen_rect(&points, &eye, lens.get_clip_from_view(), size).expect("in front of the eye");
    assert!(part.x < size.x / 2 && part.y < size.y / 2, "{at} {part}");
    let sub = lens.get_clip_from_view_for_sub(&SubCameraView { full_size: size, offset: at.as_vec2(), size: part });
    let pixel = |clip_from_view: Mat4, area: Vec2, point: Vec3| {
        let clip = clip_from_view * eye.to_matrix().inverse() * point.extend(1.0);
        Vec2::new(clip.x / clip.w + 1.0, 1.0 - clip.y / clip.w) * 0.5 * area
    };
    for point in points {
        let full = pixel(lens.get_clip_from_view(), size.as_vec2(), point);
        let within = pixel(sub, part.as_vec2(), point);
        assert!((full - (within + at.as_vec2())).length() < 0.01, "{full} {within}");
        assert!(within.cmpge(Vec2::ZERO).all() && within.cmple(part.as_vec2()).all(), "{within}");
    }
    let behind = [points[0], eye.translation - *eye.forward()];
    assert_eq!(screen_rect(&behind, &eye, lens.get_clip_from_view(), size), None);
}

#[test]
fn a_mirrored_model_draws_only_in_child_scenes_until_unmarked() {
    use crate::world::components::CASTER_LAYER;
    let mut world = bevy::ecs::world::World::new();
    let model = world.spawn(Mirrored).id();
    let draw = world.spawn((RenderLayers::from_layers(&[0, CASTER_LAYER]), ChildOf(model))).id();
    let system = world.register_system(mirrored_draws);
    world.run_system(system).expect("runs");
    assert_eq!(world.get::<RenderLayers>(draw), Some(&RenderLayers::from_layers(&[MIRRORED_LAYER, CASTER_LAYER])));
    world.entity_mut(model).remove::<Mirrored>();
    world.run_system(system).expect("runs");
    assert_eq!(world.get::<RenderLayers>(draw), Some(&RenderLayers::from_layers(&[0, CASTER_LAYER])));
}

#[test]
fn an_eye_through_a_portal_to_itself_stays_put() {
    let side = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let origin = Vec3::new(3.0, 4.0, 5.0);
    let eye = Transform::from_translation(Vec3::new(90.0, 7.0, -5.0)).looking_to(Vec3::new(1.0, 0.2, 0.3), Vec3::Y);
    let warped = warped_eye(side, side, origin, &eye);
    assert!(near(warped.translation, eye.translation), "{warped:?}");
    assert!(near(*warped.forward(), *eye.forward()) && near(*warped.up(), *eye.up()), "{warped:?}");
}

#[test]
fn the_eye_moves_and_turns_as_an_actor_warps() {
    let here = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let there = frame([500.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let origin = Vec3::new(-8.0, 2.0, 1.0);
    let start = SceneView::look_from([90.0, 0.0, 0.0].into(), Rotator::default(), origin);
    let eye = Transform::from_translation(start.position).with_rotation(start.rotation);
    let warped = warped_eye(here, there, origin, &eye);
    assert!(near(warped.translation, Vec3::from(to_bevy([500.0, -10.0, 0.0])) + origin), "{warped:?}");
    assert!(near(*warped.forward(), Vec3::from(to_bevy([0.0, 1.0, 0.0]))), "{warped:?}");
    assert!(near(*warped.up(), Vec3::Y), "{warped:?}");
}

#[test]
fn a_portal_straight_ahead_is_a_plain_near_plane_at_its_distance() {
    let side = frame([0.0, -10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let plane = view_clip_plane(&Through::Warp { this_side: side, other_side: side }, Vec3::ZERO, &Transform::default());
    assert!((plane - Vec4::new(0.0, 0.0, -1.0, -10.0)).length() < 1e-4, "{plane}");
}

#[test]
fn the_view_plane_keeps_only_what_lies_beyond_the_portal() {
    let side = frame([40.0, 30.0, 20.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let origin = Vec3::new(5.0, -6.0, 7.0);
    let at = |point: [f32; 3]| Vec3::from(to_bevy(point)) + origin;
    for (eye, before, beyond) in [([0.0, 25.0, 30.0], [30.0, 30.0, 20.0], [60.0, 10.0, 20.0]), ([90.0, 20.0, 10.0], [50.0, 30.0, 25.0], [10.0, 35.0, 20.0])] {
        let eye = Transform::from_translation(at(eye)).looking_at(at([40.0, 30.0, 20.0]), Vec3::Y);
        let plane = view_clip_plane(&Through::Warp { this_side: side, other_side: side }, origin, &eye);
        let view = eye.compute_affine().inverse();
        let side_of = |point: [f32; 3]| plane.dot(view.transform_point3(at(point)).extend(1.0));
        assert!((plane.truncate().length() - 1.0).abs() < 1e-4);
        assert!(plane.w < 0.0, "the eye must be on the clipped side: {plane}");
        assert!(side_of(before) < 0.0 && side_of(beyond) > 0.0, "{plane}");
    }
}

#[test]
fn the_far_walk_starts_at_the_warped_eye_and_keeps_only_the_far_side() {
    let here = frame([100.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let there = frame([500.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let portal = scene(Through::Warp { this_side: here, other_side: there });
    let start = SceneView::look_from([90.0, 0.0, 0.0].into(), Rotator::default(), Vec3::ZERO);
    let eye = Transform::from_translation(start.position).with_rotation(start.rotation);
    let (at, planes) = far_walk_view(&portal, &eye, &Projection::Perspective(PerspectiveProjection::default()), Vec3::ZERO);
    let off = at - Vector::new(490.0, 0.0, 0.0);
    assert!(off.dot(off) < 1e-4, "{at:?}");
    let cut = planes.last().expect("the portal's cut");
    let side_of = |point: [f32; 3]| cut.normal.dot(point.into()) - cut.d;
    assert!(side_of([490.0, 0.0, 0.0]) < 0.0 && side_of([450.0, 5.0, 0.0]) < 0.0 && side_of([600.0, 5.0, 0.0]) > 0.0);
}

#[test]
fn a_mirror_puts_the_eye_behind_it_looking_back_and_keeps_the_room_in_front() {
    let wall = (Vector::new(1.0, 0.0, 0.0), 100.0);
    let origin = Vec3::new(3.0, -2.0, 6.0);
    let at = |point: [f32; 3]| Vec3::from(to_bevy(point)) + origin;
    let eye = Transform::from_translation(at([160.0, 20.0, 10.0])).looking_at(at([100.0, 0.0, 0.0]), Vec3::Y);
    let mirrored = mirrored_eye(wall, origin, &eye);
    assert!(near(mirrored.translation, at([40.0, 20.0, 10.0])), "{mirrored:?}");
    let flip = |direction: Vec3| Vec3::new(-direction.x, direction.y, direction.z);
    assert!(near(*mirrored.forward(), flip(*eye.forward())) && near(*mirrored.up(), flip(*eye.up())), "{mirrored:?}");
    let plane = view_clip_plane(&Through::Mirror { normal: wall.0, d: wall.1 }, origin, &mirrored);
    let view = mirrored.compute_affine().inverse();
    let side_of = |point: [f32; 3]| plane.dot(view.transform_point3(at(point)).extend(1.0));
    assert!(side_of([130.0, 5.0, 0.0]) > 0.0 && side_of([70.0, 5.0, 0.0]) < 0.0, "{plane}");
}

#[test]
fn a_mirror_seen_from_behind_shows_nothing() {
    let mirror = scene(Through::Mirror { normal: Vector::new(0.0, 0.0, 1.0), d: 50.0 });
    let from = |z: f32| Transform::from_translation(Vec3::from(to_bevy([0.0, 0.0, z])));
    assert!(shows_to(&mirror, &from(80.0), Vec3::ZERO) && !shows_to(&mirror, &from(20.0), Vec3::ZERO));
}

#[test]
fn the_mirror_walk_starts_behind_the_mirror_and_keeps_its_front() {
    let mirror = scene(Through::Mirror { normal: Vector::new(0.0, 1.0, 0.0), d: -30.0 });
    let eye = Transform::from_translation(Vec3::from(to_bevy([0.0, 10.0, 0.0]))).looking_to(Vec3::from(to_bevy([0.0, -1.0, 0.0])), Vec3::Y);
    let (at, planes) = far_walk_view(&mirror, &eye, &Projection::Perspective(PerspectiveProjection::default()), Vec3::ZERO);
    let off = at - Vector::new(0.0, -70.0, 0.0);
    assert!(off.dot(off) < 1e-4, "{at:?}");
    let cut = planes.last().expect("the mirror's cut");
    let side_of = |point: [f32; 3]| cut.normal.dot(point.into()) - cut.d;
    assert!(side_of([0.0, 0.0, 0.0]) > 0.0 && side_of([0.0, -50.0, 0.0]) < 0.0);
}

#[test]
fn a_portal_draws_into_its_share_of_the_game_view_at_its_own_angle() {
    let area = Viewport { physical_position: UVec2::new(100, 0), physical_size: UVec2::new(1000, 800), ..Default::default() };
    let portal = |rect: [f32; 4]| PortalView { rect, location: Vector::ZERO, rotation: Rotator::default(), fov: 90.0 };
    let Some((_, lens, viewport)) = portal_eye(&portal([0.5, 0.25, 0.25, 0.25]), Vec3::ZERO, &area) else { panic!("on screen") };
    assert_eq!((viewport.physical_position, viewport.physical_size), (UVec2::new(600, 200), UVec2::new(250, 200)));
    assert!((lens.fov - 2.0 * (1.0f32 / 1.25).atan()).abs() < 1e-5, "{}", lens.fov);
    let Some((_, _, clipped)) = portal_eye(&portal([0.9, 0.0, 0.5, 0.5]), Vec3::ZERO, &area) else { panic!("partly on screen") };
    assert_eq!((clipped.physical_position, clipped.physical_size), (UVec2::new(1000, 0), UVec2::new(100, 400)));
    assert!(portal_eye(&portal([1.2, 0.0, 0.5, 0.5]), Vec3::ZERO, &area).is_none());
    assert!(portal_eye(&portal([f32::NAN, 0.0, 0.5, 0.5]), Vec3::ZERO, &area).is_none());
    let mut invalid = portal([0.0, 0.0, 1.0, 1.0]);
    for fov in [f32::NAN, 0.0, 180.0] {
        invalid.fov = fov;
        assert!(portal_eye(&invalid, Vec3::ZERO, &area).is_none());
    }
}

#[test]
fn portals_draw_in_call_order_between_the_scene_view_and_the_overlays() {
    assert!(MIRROR_ORDER < SCENE_ORDER && SCENE_ORDER < portal_order(0));
    let orders: Vec<isize> = (0..MAX_PORTALS).map(portal_order).collect();
    assert!(orders.windows(2).all(|pair| pair[0] < pair[1]), "{orders:?}");
    assert_eq!(portal_order(MAX_PORTALS + 3), portal_order(MAX_PORTALS - 1));
    assert!(portal_order(MAX_PORTALS - 1) < 1);
}

#[test]
fn the_portal_fill_covers_the_whole_view_at_its_far_end() {
    let lens = PerspectiveProjection { fov: 1.2, aspect_ratio: 2.0, near: 1.0, far: WORLD_FAR, ..Default::default() };
    let fill = fill_place(&lens);
    let reach = lens.far * (lens.fov / 2.0).tan();
    assert!((fill.translation.z + lens.far).abs() < 1e-3);
    assert!(fill.scale.y / 2.0 > reach && fill.scale.x / 2.0 > reach * lens.aspect_ratio, "{:?}", fill.scale);
}

#[test]
fn portal_polygons_fan_into_triangles() {
    let square = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
    let triangles = fan(&[square, vec![Vec3::Z]]);
    assert_eq!(triangles, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
}
