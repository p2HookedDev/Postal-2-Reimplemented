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
#[path = "../../p2-tests/unit/p2-viewer/skinning.rs"]
mod tests;
