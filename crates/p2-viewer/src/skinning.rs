use bevy::math::{Mat4, Vec3};
use p2_assets::SkeletalMesh;

pub(crate) fn skin_points(mesh: &SkeletalMesh, inverse_bind: &[Mat4], pose: &[Mat4]) -> Vec<[f32; 3]> {
    let moves: Vec<Mat4> = inverse_bind.iter().zip(pose).map(|(inverse, pose)| *pose * *inverse).collect();
    mesh.positions
        .iter()
        .zip(mesh.point_influences())
        .map(|(&point, influences)| {
            let point = Vec3::from(point);
            let skinned: Vec3 = influences
                .iter()
                .filter_map(|i| moves.get(usize::from(i.bone)).map(|m| m.transform_point3(point) * i.weight))
                .sum();
            skinned.to_array()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2_bevy_assets::{bone_matrices, skin_bind, to_bevy, unreal_to_bevy};
    use p2_math::{Rotator, Vector};

    #[test]
    fn gpu_joints_match_cpu_skinning() {
        use p2_assets::{Bone, Influence};
        let bone = |parent, orientation: [f32; 4], position| Bone { name: 0, parent, num_children: 0, orientation, position };
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let mesh = SkeletalMesh {
            materials: Vec::new(),
            scale: Vector::new(1.0, 1.0, 1.0),
            origin: Vector::ZERO,
            rot_origin: Rotator::ZERO,
            positions: vec![[10.0, 20.0, 30.0]],
            influences: vec![Influence { bone: 0, weight: 0.25 }, Influence { bone: 1, weight: 0.75 }],
            influence_starts: vec![0, 2],
            wedges: Vec::new(),
            indices: Vec::new(),
            sections: Vec::new(),
            bones: vec![bone(0, [0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]), bone(0, [0.0, 0.0, half, half], [5.0, 0.0, 0.0])],
            default_animation: 0,
            attach_aliases: Vec::new(),
        };
        let parents = [0, 0];
        let posed = [([0.0, half, 0.0, half], [4.0, 0.0, -2.0]), ([half, 0.0, 0.0, half], [0.0, 7.0, 0.0])];
        let pose = bone_matrices(&parents, &posed);
        let bind = bone_matrices(&parents, &mesh.bones.iter().map(|b| (b.orientation, b.position)).collect::<Vec<_>>());
        let cpu = Vec3::from(to_bevy(skin_points(&mesh, &bind.iter().map(Mat4::inverse).collect::<Vec<_>>(), &pose)[0]));
        let (inverse, transforms) = skin_bind(&mesh);
        let vertex = Vec3::from(to_bevy(mesh.positions[0]));
        let gpu: Vec3 = mesh
            .influences_of(0)
            .iter()
            .map(|i| (unreal_to_bevy(pose[usize::from(i.bone)]).to_matrix() * inverse[usize::from(i.bone)]).transform_point3(vertex) * i.weight)
            .sum();
        assert!(cpu.distance(gpu) < 1e-3, "cpu {cpu} gpu {gpu}");
        for (at, inverse) in transforms.iter().zip(&inverse) {
            let moved = (at.to_matrix() * *inverse).transform_point3(vertex);
            assert!(moved.distance(vertex) < 1e-3, "{moved} vs {vertex}");
        }
    }
}
