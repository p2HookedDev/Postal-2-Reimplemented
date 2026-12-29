use super::*;
use bevy::math::Quat;

#[test]
fn unreal_placement() {
    let identity = unreal_transform([1.0, 2.0, 3.0].into(), [0; 3].into(), [1.0; 3].into(), [0.0; 3].into());
    assert!(identity.translation.abs_diff_eq(Vec3::new(1.0, 3.0, 2.0), 1e-5));
    assert!(identity.rotation.abs_diff_eq(Quat::IDENTITY, 1e-5));
    let yawed = unreal_transform([0.0; 3].into(), [0, 16384, 0].into(), [2.0; 3].into(), [0.0; 3].into());
    assert!((yawed.rotation * Vec3::X).abs_diff_eq(Vec3::Z, 1e-5));
    assert!(yawed.scale.abs_diff_eq(Vec3::splat(2.0), 1e-5));
    let pitched = unreal_transform([0.0; 3].into(), [16384, 0, 0].into(), [1.0; 3].into(), [0.0; 3].into());
    assert!((pitched.rotation * Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));
    let pivoted = unreal_transform([5.0, 0.0, 0.0].into(), [0, 16384, 0].into(), [3.0; 3].into(), [10.0, 0.0, 0.0].into());
    assert!(pivoted.transform_point(Vec3::new(10.0, 0.0, 0.0)).abs_diff_eq(Vec3::new(5.0, 0.0, 0.0), 1e-4));
}

#[test]
fn actor_placement_keeps_the_old_bits() {
    let bits = |t: Transform| (t.translation.to_array().map(f32::to_bits), t.rotation.to_array().map(f32::to_bits), t.scale.to_array().map(f32::to_bits));
    for (location, rotation, scale, pre_pivot) in [
        ([120.5, -33.25, 7.0], [3000, -12000, 7000], [1.5, 0.75, 2.0], [10.0, -4.5, 3.25]),
        ([-2048.0, 512.3, -96.7], [-16384, 49152, -200], [-1.0, 1.0, 1.0], [0.0, 0.0, -48.0]),
        ([0.1, 0.2, 0.3], [70000, -70000, 32768], [0.3, 0.3, 4.0], [-1.0, 2.0, -3.0]),
        ([64.0, -8.0, 16.0], [0, 24576, 0], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0]),
    ] {
        let (location, rotation, scale, pre_pivot) = (Vector::from(location), Rotator::from(rotation), Vector::from(scale), Vector::from(pre_pivot));
        let [x, y, z] = rotation.axes().map(unreal_vec3);
        let (x, y, z) = (x * scale.x, y * scale.y, z * scale.z);
        let Vector { x: px, y: py, z: pz } = pre_pivot;
        let translation = unreal_vec3(location) - (x * px + y * py + z * pz);
        let frame = actor_to_world(location, rotation, scale, pre_pivot);
        let new = [frame.axes[0], frame.axes[1], frame.axes[2], frame.origin].map(|v| v.map(f32::to_bits));
        assert_eq!(new, [x, y, z, translation].map(|v| v.to_array().map(f32::to_bits)), "{rotation:?}");
        let old = unreal_to_bevy(Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), translation.extend(1.0)));
        assert_eq!(bits(unreal_transform(location, rotation, scale, pre_pivot)), bits(old), "{rotation:?}");
    }
}
