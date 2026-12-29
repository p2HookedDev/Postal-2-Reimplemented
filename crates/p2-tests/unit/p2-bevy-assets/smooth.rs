use super::*;
use p2_math::{Rotator, Vector};

fn mesh(positions: Vec<[f32; 3]>, wedges: Vec<Wedge>, indices: Vec<u16>, sections: Vec<SkelMeshSection>) -> SkeletalMesh {
    let points = positions.len() as u32;
    SkeletalMesh {
        materials: Vec::new(),
        scale: Vector::new(1.0, 1.0, 1.0),
        origin: Vector::ZERO,
        rot_origin: Rotator::ZERO,
        positions,
        influences: (0..points).map(|_| Influence { bone: 0, weight: 1.0 }).collect(),
        influence_starts: (0..=points).collect(),
        wedges,
        indices,
        sections,
        bones: Vec::new(),
        default_animation: 0,
        attach_aliases: Vec::new(),
    }
}

fn quad() -> SkeletalMesh {
    let wedge = |point, u, v| Wedge { point, uv: [u, v] };
    let wedges = vec![wedge(0, 0.0, 0.0), wedge(1, 1.0, 0.0), wedge(2, 1.0, 1.0), wedge(0, 0.5, 0.5), wedge(2, 0.9, 0.9), wedge(3, 0.0, 1.0)];
    let sections = vec![SkelMeshSection { material: 0, first_face: 0, num_faces: 1 }, SkelMeshSection { material: 1, first_face: 1, num_faces: 1 }];
    mesh(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], wedges, vec![0, 1, 2, 3, 4, 5], sections)
}

#[test]
fn seam_shares_the_new_point_and_flat_stays_flat() {
    let source = quad();
    let out = smoothed_skeletal_mesh(&source).unwrap();
    assert_eq!(out.indices.len(), 8 * 3);
    assert_eq!(out.positions.len(), 4 + 5);
    assert_eq!(out.wedges.len(), 6 + 6);
    assert_eq!(out.positions[..4], source.positions[..]);
    assert!(out.positions.iter().all(|p| p[2] == 0.0));
    let diagonal: Vec<&Wedge> = out.wedges[6..].iter().filter(|w| out.positions[w.point as usize] == [0.5, 0.5, 0.0]).collect();
    assert_eq!(diagonal.len(), 2);
    assert_eq!(diagonal[0].point, diagonal[1].point);
    assert_ne!(diagonal[0].uv, diagonal[1].uv);
    assert_eq!(out.influence_starts.len(), out.positions.len() + 1);
}

#[test]
fn sections_stay_contiguous_and_cover_every_face() {
    let out = smoothed_skeletal_mesh(&quad()).unwrap();
    let ranges: Vec<(u16, u16)> = out.sections.iter().map(|s| (s.first_face, s.num_faces)).collect();
    assert_eq!(ranges, [(0, 4), (4, 4)]);
    assert_eq!(out.sections.iter().map(|s| usize::from(s.num_faces)).sum::<usize>() * 3, out.indices.len());
}

#[test]
fn new_point_influences_merge_by_bone() {
    let mut source = quad();
    source.influences = vec![
        Influence { bone: 0, weight: 1.0 },
        Influence { bone: 0, weight: 1.0 },
        Influence { bone: 0, weight: 0.5 },
        Influence { bone: 1, weight: 0.5 },
        Influence { bone: 2, weight: 1.0 },
    ];
    source.influence_starts = vec![0, 1, 2, 4, 5];
    let out = smoothed_skeletal_mesh(&source).unwrap();
    let middle = out.positions.iter().position(|&p| p == [0.5, 0.5, 0.0]).unwrap();
    let influences = out.influences_of(middle);
    assert_eq!(influences, [Influence { bone: 0, weight: 0.75 }, Influence { bone: 1, weight: 0.25 }]);
    for point in 0..out.positions.len() {
        let total: f32 = out.influences_of(point).iter().map(|i| i.weight).sum();
        assert!((total - 1.0).abs() < 1e-6, "point {point}: {total}");
    }
}

#[test]
fn crease_stays_straight_and_rounding_is_capped() {
    let ends = [Vec3::ZERO, Vec3::X * 10.0];
    let crease = rounded_midpoint(ends, [Vec3::Z, Vec3::new(1.0, 0.0, 0.2).normalize()]);
    assert_eq!(crease, Vec3::X * 5.0);
    let normals = |degrees: f32| {
        let tilt = degrees.to_radians();
        [Vec3::new(-tilt.sin(), 0.0, tilt.cos()), Vec3::new(tilt.sin(), 0.0, tilt.cos())]
    };
    let gentle = rounded_midpoint(ends, normals(10.0));
    assert!(gentle.z > 0.0 && gentle.z < MOVE_CAP * 10.0, "{gentle}");
    let capped = rounded_midpoint(ends, normals(28.0));
    assert!((capped.z - MOVE_CAP * 10.0).abs() < 1e-4, "{capped}");
    assert!((capped.x - 5.0).abs() < 1e-5);
}

#[test]
fn oversized_mesh_is_refused() {
    let mut source = quad();
    source.sections[1].first_face = 20_000;
    assert!(smoothed_skeletal_mesh(&source).is_none());
    let triangles = 12_000u32;
    let positions = (0..triangles * 3).map(|i| [i as f32, (i % 3) as f32, 0.0]).collect();
    let wedges = (0..triangles * 3).map(|point| Wedge { point, uv: [0.0; 2] }).collect();
    let indices = (0..triangles * 3).map(|i| i as u16).collect();
    let sections = vec![SkelMeshSection { material: 0, first_face: 0, num_faces: triangles as u16 }];
    assert!(smoothed_skeletal_mesh(&mesh(positions, wedges, indices, sections)).is_none());
}
