use bevy::math::{Mat4, Vec3, Vec4};
use bevy::transform::components::Transform;
use p2_assets::pose::actor_to_world;
use p2_math::{Rotator, Vector};

/// Unreal (X forward, Y right, Z up, left-handed) to Bevy (Y up, right-handed): swap Y and Z.
pub fn to_bevy(v: impl Into<[f32; 3]>) -> [f32; 3] {
    let [x, y, z] = v.into();
    [x, z, y]
}

pub fn from_bevy(v: impl Into<[f32; 3]>) -> [f32; 3] {
    let [x, y, z] = v.into();
    [x, z, y]
}

pub fn scene_to_unreal(at: Vec3, origin: Vec3) -> Vector {
    Vector::from(from_bevy(at - origin))
}

fn unreal_vec3(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub fn unreal_transform(location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> Transform {
    let frame = actor_to_world(location, rotation, scale, pre_pivot);
    if scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
        // A collapsed matrix loses the axes needed to recover its rotation.
        return Transform {
            translation: Vec3::from_array(to_bevy(frame.origin)),
            rotation: unreal_to_bevy(rotator_matrix(rotation)).rotation,
            scale: Vec3::from_array(to_bevy(scale)),
        };
    }
    let [x, y, z] = frame.axes.map(|axis| Vec3::from_array(axis).extend(0.0));
    unreal_to_bevy(Mat4::from_cols(x, y, z, Vec3::from_array(frame.origin).extend(1.0)))
}

pub fn rotator_matrix(rotation: Rotator) -> Mat4 {
    let [x, y, z] = rotation.axes().map(|axis| unreal_vec3(axis).extend(0.0));
    Mat4::from_cols(x, y, z, Vec4::W)
}

pub fn unreal_mesh_matrix(
    location: Vector,
    rotation: Mat4,
    scale: Vector,
    pre_pivot: Vector,
    mesh_scale: Vector,
    origin: Vector,
    rot_origin: Rotator,
) -> Mat4 {
    let scale = unreal_vec3(scale) * unreal_vec3(mesh_scale);
    Mat4::from_translation(unreal_vec3(location) + unreal_vec3(pre_pivot))
        * rotation
        * rotator_matrix(rot_origin)
        * Mat4::from_scale(scale)
        * Mat4::from_translation(-unreal_vec3(origin))
}

pub const AXIS_SWAP: Mat4 = Mat4::from_cols(Vec4::X, Vec4::Z, Vec4::Y, Vec4::W);

pub fn unreal_to_bevy(matrix: Mat4) -> Transform {
    Transform::from_matrix(AXIS_SWAP * matrix * AXIS_SWAP)
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/coords.rs"]
mod tests;
