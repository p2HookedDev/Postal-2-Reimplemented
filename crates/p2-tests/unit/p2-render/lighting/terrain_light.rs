use super::*;

fn light(location: Vector) -> MeshLight {
    MeshLight { location, radius: 3.0, brightness: 255.0, dynamic: true, ..MeshLight::default() }
}

#[test]
fn a_light_reaches_boxes_within_its_radius() {
    let (min, max) = ([0.0; 3], [100.0, 100.0, 10.0]);
    assert!(reaches_box(&light([50.0, 50.0, 50.0].into()), min.into(), max.into()));
    assert!(reaches_box(&light([-99.0, 50.0, 0.0].into()), min.into(), max.into()));
    assert!(!reaches_box(&light([-101.0, 50.0, 0.0].into()), min.into(), max.into()));
    assert!(reaches_box(&MeshLight { effect: LightEffect::Sunlight, ..light([1e6; 3].into()) }, min.into(), max.into()));
}

#[test]
fn lit_colors_add_the_light_over_the_baked_ones_clamped() {
    let baked = [[0.25, 0.5, 0.9, 1.0], [0.25, 0.5, 0.9, 1.0]];
    let positions = [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0]];
    let normals = [[0.0, 0.0, 1.0]; 2];
    let above = light([0.0, 0.0, 50.0].into());
    let mut out = Vec::new();
    lit_colors(&baked, &positions, &normals, &[(&above, [1.0; 3])], &mut out);
    let add = 0.5 * above.sample_intensity(positions[0].into(), normals[0].into());
    assert!(add > 0.0);
    assert_eq!(out[0], [0.25 + add, 0.5 + add, (0.9 + add).min(1.0), 1.0]);
    assert_eq!(out[1], baked[1]);
    lit_colors(&baked, &positions, &normals, &[], &mut out);
    assert_eq!(out, baked);
}
