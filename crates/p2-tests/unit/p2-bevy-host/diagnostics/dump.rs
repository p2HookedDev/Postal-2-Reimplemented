use super::*;

#[test]
fn the_folder_is_named_for_its_time_in_sortable_order() {
    let time = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).and_then(|date| date.and_hms_opt(7, 8, 9)).expect("a valid time");
    assert_eq!(folder_name(&time), "2026-11-05_07-08-09");
}

#[test]
fn shots_are_numbered_and_named_with_dashes() {
    assert_eq!(shot_name(DebugView::Off), "00-off.png");
    assert_eq!(shot_name(DebugView::SkyFill), "06-sky-fill.png");
}

#[test]
fn a_shot_waits_out_long_compiles_then_twenty_quiet_frames() {
    let mut hold = RevealHold::new(DUMP_HOLD_LIMIT);
    assert!(!(0..1000).any(|_| hold.over_after(0.015, 2)), "fifteen seconds of compiling still hold the shot");
    assert!(!(1..20).any(|_| hold.over_after(0.015, 0)));
    assert!(hold.over_after(0.015, 0), "the twentieth quiet frame takes the shot");
}
