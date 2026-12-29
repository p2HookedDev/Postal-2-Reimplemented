use super::*;

#[test]
fn the_hud_carries_every_slot_from_the_last_one_with_2d_below() {
    let mut map_screen = [false; SLOTS];
    map_screen[1] = true;
    let mut first_only = [false; SLOTS];
    first_only[0] = true;
    let cases = [
        (1, [false; SLOTS], true, [HUD_SLOT, 1, 2, 3]),
        (2, [false; SLOTS], true, [HUD_SLOT, HUD_SLOT, 2, 3]),
        (2, map_screen, true, [0, HUD_SLOT, 2, 3]),
        (2, first_only, true, [HUD_SLOT, HUD_SLOT, 2, 3]),
        (2, [false; SLOTS], false, [0, 1, 2, 3]),
        (0, [false; SLOTS], true, [0, 1, 2, 3]),
    ];
    for (shown, canvas_below, hud_carries, routes) in cases {
        assert_eq!(overlay_routes(shown, canvas_below, hud_carries), routes, "{shown} {canvas_below:?} {hud_carries}");
    }
}
