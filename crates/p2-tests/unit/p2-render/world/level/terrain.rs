use super::*;

#[test]
fn a_null_or_missing_decoration_material_has_none() {
    let materials = [7, 0];
    assert_eq!(decoration_material(&materials, 0), Some(7));
    assert_eq!(decoration_material(&materials, 1), None);
    assert_eq!(decoration_material(&materials, 2), None);
}

#[test]
fn a_vertex_between_texel_centres_reaches_both_texels() {
    let alpha = [0, 255, 0, 0];
    let at = |texel: f32| [(texel + 0.5) / 4.0, 0.5];
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(0.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0 - 1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(3.0)), 0.0);
}
