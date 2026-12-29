use super::{StatFlow, StatRow, StatTime, stat_rows};
use crate::classes;

fn ms(stat: StatTime) -> f32 {
    match stat {
        StatTime::Frame => 16.0,
        StatTime::Actor => 2.5,
        StatTime::Hud => 0.25,
    }
}

fn line(text: &str) -> StatRow {
    StatRow::Line(text.to_owned())
}

#[test]
fn only_the_readouts_whose_flag_is_on_are_drawn() {
    assert!(stat_rows(|_| false, ms).is_empty());
    let rows = stat_rows(|flag| flag.id() == classes::Engine::bShowRenderStats.id(), ms);
    assert_eq!(rows[..4], [StatRow::Title("- Frame ---------"), line("16.00 Frame ms"), line("0.00 Render ms"), StatRow::Title("- BSP -----------")]);
    assert_eq!(rows.last(), Some(&line("0.00 Render ms")));
}

#[test]
fn the_readouts_come_in_retail_order_with_their_line_formats() {
    let rows = stat_rows(|_| true, ms);
    let titles: Vec<_> = rows.iter().filter_map(|row| if let StatRow::Title(title) = row { Some(*title) } else { None }).collect();
    assert_eq!(titles[10..], ["- StaticMesh ---", "- Collision ----", "- Karma --------", "- Fluid  --------", "- Game ---------", "- Hardware -----", "- Net ----------"]);
    for text in ["2.50 Actor ms", "0.25 HUD PostRender ms", "0 Move", "0 KByte TextureBytes", "0.0 PushState ms [0]", "In: 0, Out: 0 Unorderd"] {
        assert!(rows.contains(&line(text)), "{text}");
    }
    assert_eq!(rows.last(), Some(&line("0 PV")));
}

#[test]
fn rows_flow_down_then_into_the_next_column_near_the_bottom() {
    let mut flow = StatFlow::new(100.0);
    assert_eq!(flow.next(&StatRow::Title("t")), [8.0, 12.0]);
    flow.y = 50.0;
    assert_eq!(flow.next(&line("a")), [8.0, 50.0]);
    flow.y = 68.0;
    assert_eq!(flow.next(&line("b")), [208.0, 8.0]);
    flow.y = 66.0;
    assert_eq!(flow.next(&StatRow::Title("t")), [408.0, 8.0]);
}
