use super::*;

#[test]
fn bone_scale_reaches_children() {
    let local = [([0.0, 0.0, 0.0, 1.0], [0.0; 3]), ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0])];
    let scaled = scaled_bone_matrices(&[0, 0], &local, |bone| if bone == 0 { 2.0 } else { 1.0 });
    assert!(scaled[1].transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::new(20.0, 0.0, 0.0), 1e-5));
    assert_eq!(bone_matrices(&[0, 0], &local)[1].transform_point3(Vec3::ZERO), Vec3::new(10.0, 0.0, 0.0));
}

#[test]
fn the_drawn_pose_matches_glam_composition() {
    use bevy::math::Quat;
    let local = [([0.1, 0.2, 0.3, 0.927], [1.0, 2.0, 3.0]), ([0.0, 0.0, 0.383, 0.924], [10.0, 0.0, 0.0]), ([0.5, 0.0, 0.0, 0.866], [0.0, 5.0, 0.0])];
    let parents = [0, 0, 1];
    let scale = |bone: usize| [1.0_f32, 1.5, 0.5][bone];
    let mut glam: Vec<Mat4> = Vec::new();
    for (bone, &([x, y, z, w], position)) in local.iter().enumerate() {
        let rotation = Quat::from_xyzw(x, y, z, w).normalize();
        let rotation = if bone == 0 { rotation } else { rotation.conjugate() };
        let matrix = Mat4::from_scale_rotation_translation(Vec3::splat(scale(bone)), rotation, Vec3::from(position));
        glam.push(if bone == 0 { matrix } else { glam[parents[bone]] * matrix });
    }
    for (drawn, expected) in scaled_bone_matrices(&parents, &local, scale).iter().zip(&glam) {
        assert!(drawn.abs_diff_eq(*expected, 1e-5), "{drawn} vs {expected}");
    }
}
