use super::*;

#[test]
fn only_a_movie_texture_needs_sizes_that_are_powers_of_two() {
    let texture = MovieState { needs_power_of_two: true, ..MovieState::default() };
    assert!(plays_at_size(&texture, 256, 128));
    assert!(!plays_at_size(&texture, 320, 256));
    assert!(plays_at_size(&MovieState::default(), 320, 240));
}
