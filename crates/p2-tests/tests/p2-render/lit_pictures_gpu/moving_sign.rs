use bevy::app::App;
use bevy::camera::{Camera3d, PerspectiveProjection};
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{On, ResMut, Resource, With};
use bevy::math::{Quat, Vec3};
use bevy::prelude::Transform;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};

use super::{ARRANGEMENTS, CONTRAST, DEPTH, Look, SIZE, SignFace, SignLight, apart, check_lettering, coverage, scene, settled, sign};

const ANGLES: [f32; 3] = [-0.45, 0.45, -0.3];
const BLOCKS: [f32; 3] = [-5.5, 0.0, 5.5];
const INSIDE: [f32; 3] = [-0.8, 0.0, 0.8];

const VIEWS: usize = 61;

fn eye(angle: f32) -> Transform {
    let mut eye = Transform::IDENTITY;
    eye.rotate_around(Vec3::Z * DEPTH, Quat::from_rotation_y(angle));
    eye
}

fn pixel(angle: f32, x: f32, y: f32) -> usize {
    let seen = eye(angle).compute_affine().inverse().transform_point3(Vec3::new(x, y, DEPTH));
    let half = -seen.z * (PerspectiveProjection::default().fov / 2.0).tan();
    let [column, row] = [1.0 + seen.x / half, 1.0 - seen.y / half].map(|side| {
        assert!((0.0..2.0).contains(&side), "sign sample outside the view at {angle}: {x}, {y}");
        (side * SIZE as f32 / 2.0) as usize
    });
    row * SIZE as usize + column
}

fn staged(look: Look, faces: &[SignFace]) -> (App, Entity) {
    let (mut app, ()) = scene(look, |world, look, _| sign(world, look, SignLight::Vertex, faces));
    let world = app.world_mut();
    let camera = world.query_filtered::<Entity, With<Camera3d>>().single(world).expect("one camera");
    (app, camera)
}

fn moved(before: &[u8], after: &[u8]) -> usize {
    before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0)
        .filter(|(a, b)| apart([a[0], a[1], a[2]], [b[0], b[1], b[2]]) > CONTRAST)
        .count()
}

fn panned(look: Look, faces: &[SignFace]) -> [Vec<u8>; ANGLES.len()] {
    let (mut app, camera) = staged(look, faces);
    let views = ANGLES.map(|angle| {
        *app.world_mut().get_mut::<Transform>(camera).unwrap() = eye(angle);
        settled(&mut app, look)
    });
    for (turn, pair) in views.windows(2).enumerate() {
        let moved = moved(&pair[0], &pair[1]);
        assert!(moved > SIZE as usize, "{look:?} {faces:?}: turn {turn} changed only {moved} pixels");
    }
    views
}

fn check_views<const N: usize>(look: Look, angles: [f32; N], drawn: &[[Vec<u8>; N]; 4]) {
    for (view, angle) in angles.into_iter().enumerate() {
        let frames = drawn.each_ref().map(|views| views[view].as_slice());
        for (column, x) in (0..).zip(BLOCKS) {
            for (row, y) in (0..).zip(BLOCKS.into_iter().rev()) {
                for (across, up) in INSIDE.into_iter().flat_map(|across| INSIDE.map(|up| (across, up))) {
                    check_lettering(coverage(column, row), pixel(angle, x + across, y + up), frames, format_args!("{look:?} view {view} from {angle}"));
                }
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn solid_lettering_hides_the_face_behind_it_after_each_camera_turn() {
    for look in [Look::Retail, Look::Modern] {
        check_views(look, ANGLES, &ARRANGEMENTS.map(|faces| panned(look, faces)));
    }
}

#[derive(Resource)]
struct Sweep([Vec<u8>; VIEWS]);

fn swept(look: Look, faces: &[SignFace], angles: [f32; VIEWS]) -> [Vec<u8>; VIEWS] {
    let (mut app, camera) = staged(look, faces);
    *app.world_mut().get_mut::<Transform>(camera).unwrap() = eye(angles[0]);
    let first = settled(&mut app, look);

    let world = app.world_mut();
    let stream = world.query_filtered::<Entity, With<Readback>>().single(world).expect("one target");
    let request = world.entity_mut(stream).take::<Readback>().unwrap();
    world.insert_resource(Sweep(std::array::from_fn(|_| Vec::new())));
    for (view, angle) in angles.into_iter().enumerate() {
        let world = app.world_mut();
        *world.get_mut::<Transform>(camera).unwrap() = eye(angle);
        let id = world.spawn(request.clone()).observe(move |mut event: On<ReadbackComplete>, mut frames: ResMut<Sweep>| {
            assert!(frames.0[view].is_empty(), "duplicate capture for view {view}");
            frames.0[view] = std::mem::take(&mut event.data);
        }).id();
        app.update();
        app.world_mut().entity_mut(id).remove::<Readback>();
    }
    app.world_mut().entity_mut(stream).insert(request);
    let last = settled(&mut app, look);
    let frames = app.world_mut().remove_resource::<Sweep>().unwrap().0;
    for (view, frame) in frames.iter().enumerate() {
        assert_eq!(frame.len(), (SIZE * SIZE * 4) as usize, "{look:?} {faces:?}: missing view {view}");
    }
    assert!(frames[0] == first && frames[VIEWS - 1] == last, "{look:?} {faces:?}: endpoints differ from settled views");
    let changed = moved(&first, &last);
    assert!(changed > SIZE as usize, "{look:?} {faces:?}: the sweep changed only {changed} pixels");
    let mut distinct: Vec<_> = frames.iter().collect();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() > VIEWS / 2, "{look:?} {faces:?}: only {} different views", distinct.len());
    frames
}

#[test]
#[ignore = "needs a GPU"]
fn solid_lettering_hides_the_face_behind_it_in_every_frame_of_a_camera_sweep() {
    let angles = std::array::from_fn(|i| ANGLES[0] + (ANGLES[1] - ANGLES[0]) * i as f32 / (VIEWS - 1) as f32);
    for look in [Look::Retail, Look::Modern] {
        check_views(look, angles, &ARRANGEMENTS.map(|faces| swept(look, faces, angles)));
    }
}
