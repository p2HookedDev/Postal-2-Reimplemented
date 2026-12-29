use super::*;

#[test]
fn banking_moves_the_current_roll_to_the_target_side() {
    assert_eq!(same_side(65000, 100), -536);
    assert_eq!(same_side(100, 60000), 65636);
    assert_eq!(same_side(100, 200), 100);
    assert_eq!(same_side(65000, 60000), 65000);
}

#[test]
fn roll_eases_back_to_level_from_either_side() {
    assert_eq!(level_roll(1000, 0.0625), 500);
    assert_eq!(level_roll(65000, 0.0625), 65268);
    assert_eq!(level_roll(-536, 1.0), 0);
}
