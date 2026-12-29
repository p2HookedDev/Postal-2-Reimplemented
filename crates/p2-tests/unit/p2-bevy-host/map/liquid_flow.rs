use super::*;

#[test]
fn a_puddle_seed_is_never_zero() {
    assert_eq!(puddle_seed(7), 8);
    assert_eq!(puddle_seed(1023), 1);
}
