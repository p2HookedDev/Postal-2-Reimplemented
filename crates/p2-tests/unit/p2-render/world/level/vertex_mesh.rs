use super::*;
use p2_assets::{VertFace, VertWedge};

fn quad_mesh() -> VertMesh {
    let square = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
    let raised = square.map(|[x, y, _]| [x, y, 2.0]);
    let wedge = |vertex, uv| VertWedge { vertex, uv };
    VertMesh {
        materials: vec![7, 8],
        scale: Vector::new(1.0, 1.0, 1.0),
        origin: Vector::ZERO,
        rot_origin: Rotator::default(),
        frame_verts: 4,
        frames: 2,
        positions: square.into_iter().chain(raised).collect(),
        wedges: vec![wedge(0, [0.0, 0.0]), wedge(1, [1.0, 0.0]), wedge(2, [1.0, 1.0]), wedge(3, [0.0, 1.0]), wedge(2, [0.5, 0.5])],
        faces: vec![VertFace { wedges: [0, 1, 2], material: 1 }, VertFace { wedges: [0, 4, 3], material: 0 }, VertFace { wedges: [0, 1, 9], material: 0 }],
        sequences: Vec::new(),
    }
}

#[test]
fn each_material_is_one_part_and_a_seam_wedge_draws_its_own_vertex() {
    let parts = vertex_parts(&quad_mesh());
    assert_eq!(parts.iter().map(|part| part.material).collect::<Vec<_>>(), [0, 1]);
    assert_eq!((parts[0].points.as_slice(), parts[0].indices.as_slice()), ([0, 2, 3].as_slice(), [0, 1, 2].as_slice()));
    assert_eq!(parts[0].uvs[1], [0.5, 0.5]);
    assert_eq!((parts[1].points.as_slice(), parts[1].indices.as_slice()), ([0, 1, 2].as_slice(), [0, 1, 2].as_slice()));
}

#[test]
fn a_frame_mix_steps_through_its_sequence_and_wraps_inside_it() {
    assert_eq!(FrameMix::in_sequence(10, 4, 0.0), FrameMix { from: 10, to: 11, t: 0.0 });
    assert_eq!(FrameMix::in_sequence(10, 4, 0.375), FrameMix { from: 11, to: 12, t: 0.5 });
    assert_eq!(FrameMix::in_sequence(10, 4, 0.875), FrameMix { from: 13, to: 10, t: 0.5 });
    assert_eq!(FrameMix::in_sequence(10, 4, 1.0), FrameMix { from: 10, to: 11, t: 0.0 });
    assert_eq!(FrameMix::in_sequence(10, 4, -0.5), FrameMix { from: 10, to: 11, t: 0.0 });
    assert_eq!(FrameMix::in_sequence(5, 0, 0.5), FrameMix { from: 5, to: 5, t: 0.0 });
}

#[test]
fn points_blend_between_two_frames_and_a_missing_frame_draws_the_first() {
    let mesh = quad_mesh();
    let halfway = frame_points(&mesh, FrameMix { from: 0, to: 1, t: 0.5 });
    assert_eq!(halfway[2], Vec3::from(to_bevy([1.0f32, 1.0, 1.0])));
    assert_eq!(frame_points(&mesh, FrameMix { from: 0, to: 5, t: 0.5 }), frame_points(&mesh, FrameMix::FIRST));
}

#[test]
fn a_flat_mesh_has_one_unit_normal_at_every_shared_point() {
    let mesh = quad_mesh();
    let normals = point_normals(&mesh, &frame_points(&mesh, FrameMix::FIRST));
    let up = normals[0];
    assert!((up.length() - 1.0).abs() < 1e-5 && up.abs().abs_diff_eq(Vec3::from(to_bevy([0.0f32, 0.0, 1.0])), 1e-5));
    assert!(normals.iter().all(|normal| normal.abs_diff_eq(up, 1e-5)));
}

#[test]
fn a_frame_change_rewrites_positions_from_the_shared_points() {
    let mesh = quad_mesh();
    let part = &vertex_parts(&mesh)[1];
    let raised = part.pick(&frame_points(&mesh, FrameMix { from: 1, to: 1, t: 0.0 }));
    assert_eq!(raised, [[0.0f32, 0.0, 2.0], [1.0, 0.0, 2.0], [1.0, 1.0, 2.0]].map(to_bevy));
}
