use super::*;

#[test]
fn the_hud_carries_every_slot_from_the_last_one_with_2d_below() {
    let cases: &[(usize, &[usize], bool, usize)] = &[
        (1, &[], true, 0),
        (2, &[], true, 0),
        (2, &[1], true, 1),
        (2, &[0], true, 0),
        (2, &[], false, 2),
        (0, &[0], true, 0),
        (80, &[0, 4, 65], true, 65),
        (80, &[0, 4, 65], false, 80),
        (80, &[], true, 0),
    ];
    for &(shown, canvas_below, hud_carries, first) in cases {
        assert_eq!(first_carried_slot(shown, canvas_below, hud_carries), first, "{shown} {canvas_below:?} {hud_carries}");
    }
}
