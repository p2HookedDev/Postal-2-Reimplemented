use super::*;

#[test]
fn a_cube_on_either_side_leaves_the_other_side_as_the_base() {
    let is_cube = |side: &&str| *side == "cube";
    assert_eq!(split_by_cube(["cube", "base"], is_cube), Ok(["cube", "base"]));
    assert_eq!(split_by_cube(["base", "cube"], is_cube), Ok(["cube", "base"]));
    assert_eq!(split_by_cube(["base", "color"], is_cube), Err(["base", "color"]));
}

fn walking(walks: &[usize]) -> impl FnMut(usize) -> Result<usize, Option<usize>> + '_ {
    const FALLBACKS: [Option<usize>; 4] = [None, Some(2), Some(3), None];
    move |at| if walks.contains(&at) { Ok(at) } else { Err(FALLBACKS[at]) }
}

#[test]
fn a_failed_material_draws_its_first_fallback_that_walks() {
    assert_eq!(first_drawn(Some(1), walking(&[1, 3])), Some(1));
    assert_eq!(first_drawn(Some(1), walking(&[3])), Some(3));
    assert_eq!(first_drawn(Some(1), walking(&[])), None);
    assert_eq!(first_drawn(None, walking(&[1])), None);
}

#[test]
fn a_fallback_cycle_ends() {
    assert_eq!(first_drawn(Some(0), |at: usize| Err::<(), _>(Some(1 - at))), None);
}

#[test]
fn a_specular_tint_dims_the_cube_and_keeps_alpha() {
    let mut texels = [[255, 255, 255, 200], [100, 200, 0, 7]];
    tint_texels(&mut texels, [47, 47, 0, 255]);
    assert_eq!(texels, [[47, 47, 0, 200], [18, 37, 0, 7]]);
}
