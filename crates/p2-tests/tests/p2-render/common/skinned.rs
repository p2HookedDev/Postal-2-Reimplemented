use bevy::mesh::Mesh;
use p2_assets::{Influence, SkelMeshSection, SkeletalMesh, Wedge};
use p2_math::{Rotator, Vector};

pub(super) fn skinned_section() -> Mesh {
    let mesh = SkeletalMesh {
        materials: Vec::new(),
        scale: Vector::new(1.0, 1.0, 1.0),
        origin: Vector::ZERO,
        rot_origin: Rotator::ZERO,
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        influences: vec![Influence { bone: 0, weight: 1.0 }; 3],
        influence_starts: vec![0, 1, 2, 3],
        wedges: (0..3).map(|point| Wedge { point, uv: [0.0; 2] }).collect(),
        indices: vec![0, 1, 2],
        sections: vec![SkelMeshSection { material: 0, first_face: 0, num_faces: 1 }],
        bones: Vec::new(),
        default_animation: 0,
        attach_aliases: Vec::new(),
    };
    p2_bevy_assets::skeletal_mesh_to_meshes(&mesh, true).remove(0).0
}
