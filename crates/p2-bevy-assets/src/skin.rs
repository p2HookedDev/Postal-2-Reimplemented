use bevy::asset::RenderAssetUsages;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::transform::components::Transform;
use p2_assets::SkeletalMesh;
use p2_assets::pose::{Frame, MeshDirection, bone_frames, bone_frames_into};
use crate::coords::{AXIS_SWAP, to_bevy, unreal_to_bevy};

pub fn bone_matrices(parents: &[usize], local: &[([f32; 4], [f32; 3])]) -> Vec<Mat4> {
    scaled_bone_matrices(parents, local, |_| 1.0)
}

pub fn scaled_bone_matrices(parents: &[usize], local: &[([f32; 4], [f32; 3])], scale: impl Fn(usize) -> f32) -> Vec<Mat4> {
    bone_frames(parents, local, scale, &[]).iter().map(frame_matrix).collect()
}

pub fn scaled_bone_matrices_into(parents: &[usize], local: &[([f32; 4], [f32; 3])], scale: impl Fn(usize) -> f32, directions: &[(usize, MeshDirection)], frames: &mut Vec<Frame>, world: &mut Vec<Mat4>) {
    bone_frames_into(parents, local, scale, directions, frames);
    world.clear();
    world.extend(frames.iter().map(frame_matrix));
}

pub fn frame_matrix(frame: &Frame) -> Mat4 {
    let [x, y, z] = frame.axes.map(Vec3::from);
    Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), Vec3::from(frame.origin).extend(1.0))
}

pub fn skin_bind(mesh: &SkeletalMesh) -> (Vec<Mat4>, Vec<Transform>) {
    let binds = skin_bind_matrices(mesh);
    (binds.iter().map(|bind| AXIS_SWAP * bind.inverse() * AXIS_SWAP).collect(), binds.into_iter().map(unreal_to_bevy).collect())
}

fn skin_bind_matrices(mesh: &SkeletalMesh) -> Vec<Mat4> {
    let parents: Vec<usize> = mesh.bones.iter().map(|b| b.parent).collect();
    let local: Vec<_> = mesh.bones.iter().map(|b| (b.orientation, b.position)).collect();
    bone_matrices(&parents, &local)
}

pub fn skeletal_mesh_to_meshes(mesh: &SkeletalMesh, gpu_skin: bool) -> Vec<(Mesh, u16)> {
    let position = |point: u32| mesh.positions.get(point as usize).copied().unwrap_or_default();
    let mut point_normals = vec![Vec3::ZERO; mesh.positions.len()];
    for face in mesh.indices.as_chunks::<3>().0 {
        if let [Some(a), Some(b), Some(c)] = face.map(|w| mesh.wedges.get(usize::from(w)).map(|w| w.point)) {
            let [pa, pb, pc] = [a, b, c].map(|p| Vec3::from(to_bevy(position(p))));
            let normal = (pb - pa).cross(pc - pa);
            for p in [a, b, c] {
                if let Some(n) = point_normals.get_mut(p as usize) {
                    *n += normal;
                }
            }
        }
    }
    let positions: Vec<[f32; 3]> = mesh.wedges.iter().map(|w| to_bevy(position(w.point))).collect();
    let normals: Vec<[f32; 3]> = mesh
        .wedges
        .iter()
        .map(|w| point_normals.get(w.point as usize).copied().unwrap_or(Vec3::Y).normalize_or(Vec3::Y).to_array())
        .collect();
    let uvs: Vec<[f32; 2]> = mesh.wedges.iter().map(|w| w.uv).collect();
    let (joints, weights): (Vec<[u16; 4]>, Vec<[f32; 4]>) = if gpu_skin {
        let mut sorted = Vec::new();
        let per_point: Vec<([u16; 4], [f32; 4])> = mesh
            .point_influences()
            .map(|influences| {
                sorted.clear();
                sorted.extend_from_slice(influences);
                sorted.sort_by(|a, b| b.weight.total_cmp(&a.weight));
                let (mut joints, mut weights) = ([0u16; 4], [0f32; 4]);
                for (i, influence) in sorted.iter().take(4).enumerate() {
                    (joints[i], weights[i]) = (influence.bone, influence.weight);
                }
                let total: f32 = weights.iter().sum();
                if total > 0.0 {
                    weights = weights.map(|w| w / total);
                } else {
                    weights[0] = 1.0;
                }
                (joints, weights)
            })
            .collect();
        let unweighted = ([0u16; 4], [1.0, 0.0, 0.0, 0.0]);
        mesh.wedges.iter().map(|w| per_point.get(w.point as usize).copied().unwrap_or(unweighted)).unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    mesh.sections
        .iter()
        .map(|section| {
            let start = usize::from(section.first_face) * 3;
            let end = (start + usize::from(section.num_faces) * 3).min(mesh.indices.len());
            let indices = mesh.indices.get(start..end).unwrap_or_default().to_vec();
            let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone());
            out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.clone());
            out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
            out.insert_indices(Indices::U16(indices));
            // Only for meshes drawn with a `SkinnedMesh`: Bevy draws any mesh with joints as skinned.
            if gpu_skin {
                out.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints.clone()));
                out.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights.clone());
                let _ = out.generate_skinned_mesh_bounds();
            }
            (out, section.material)
        })
        .collect()
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/skin.rs"]
mod tests;
