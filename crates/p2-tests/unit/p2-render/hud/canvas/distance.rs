use super::*;

#[test]
fn a_row_measures_from_the_glyph_edge() {
    assert_eq!(signed_distance(&[false, false, true, false, false], 5, 1), vec![1.5, 0.5, -0.5, 0.5, 1.5]);
    assert_eq!(signed_distance(&[false, true, true, true, false], 5, 1), vec![0.5, -0.5, -1.5, -0.5, 0.5]);
}

#[test]
fn distances_are_euclidean_across_the_diagonal() {
    let mut inside = [false; 9];
    inside[4] = true;
    let field = signed_distance(&inside, 3, 3);
    assert_eq!(field[4], -0.5);
    assert_eq!(field[1], 0.5);
    assert!((field[0] - (2.0f32.sqrt() - 0.5)).abs() < 1e-6, "{}", field[0]);
}

#[test]
fn a_columns_distances_match_its_rows() {
    let row = signed_distance(&[true, false, false, false], 4, 1);
    assert_eq!(signed_distance(&[true, false, false, false], 1, 4), row);
}

#[test]
fn a_redrawn_page_is_solid_inside_and_clear_outside() {
    let rgba = [0, 0, 0, 0, 200, 100, 50, 255, 0, 0, 0, 0];
    let field = signed_distance(&[false, true, false], 3, 1);
    let pixels = redraw(&rgba, &field, [3, 1], 2.0, [6, 2]);
    assert_eq!(pixels.len(), 6 * 2 * 4);
    assert_eq!(&pixels[2 * 4..3 * 4], &[200, 100, 50, 255]);
    assert_eq!(pixels[3], 0);
    assert_eq!(&pixels[4 * 4..5 * 4], &[0, 0, 0, 0]);
    assert_eq!(pixels[5 * 4 + 3], 0);
}
