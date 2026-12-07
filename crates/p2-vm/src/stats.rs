//! The `STAT` readouts' numbers are our engine's own where it keeps a like counter and 0 elsewhere: our renderer is
//! not retail's Direct3D device and keeps none of its counters.

use crate::classes;
use crate::native::Field;

const TOP: f32 = 8.0;
const LEFT: f32 = 8.0;
const COLUMN_WIDTH: f32 = 200.0;
const SECTION_GAP: f32 = 4.0;
const BOTTOM_ROOM: f32 = 32.0;
pub(crate) const TITLE_COLOR: [u8; 4] = [0, 255, 255, 255];
pub(crate) const LINE_COLOR: [u8; 4] = [0, 255, 0, 255];

/// Our engine's timings the readouts show, each the last finished frame's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatTime {
    Frame,
    Actor,
    Hud,
}

impl StatTime {
    pub(crate) const COUNT: usize = 3;
}

#[derive(Clone, Copy)]
enum Format {
    Time,
    Count,
    Kilobytes,
    TimedCalls,
    InOut,
}

#[derive(Clone, Copy)]
struct Line {
    label: &'static str,
    format: Format,
    ours: Option<StatTime>,
}

impl Line {
    const fn ours(self, ours: StatTime) -> Self {
        Self { ours: Some(ours), ..self }
    }

    fn text(self, ms: impl Fn(StatTime) -> f32) -> String {
        let label = self.label;
        match self.format {
            Format::Time => format!("{:.2} {label} ms", self.ours.map_or(0.0, ms)),
            Format::Count => format!("0 {label}"),
            Format::Kilobytes => format!("0 KByte {label}"),
            Format::TimedCalls => format!("0.0 {label} ms [0]"),
            Format::InOut => format!("In: 0, Out: 0 {label}"),
        }
    }
}

const fn time_line(label: &'static str) -> Line {
    Line { label, format: Format::Time, ours: None }
}

const fn count_line(label: &'static str) -> Line {
    Line { label, format: Format::Count, ours: None }
}

const fn kilobytes(label: &'static str) -> Line {
    Line { label, format: Format::Kilobytes, ours: None }
}

const fn calls(label: &'static str) -> Line {
    Line { label, format: Format::TimedCalls, ours: None }
}

const fn in_out(label: &'static str) -> Line {
    Line { label, format: Format::InOut, ours: None }
}

struct Section {
    title: &'static str,
    lines: &'static [Line],
}

const RENDER: [Section; 11] = [
    Section { title: "- Frame ---------", lines: &[time_line("Frame").ours(StatTime::Frame), time_line("Render")] },
    Section { title: "- BSP -----------", lines: &[time_line("Render"), count_line("Sections"), count_line("Nodes"), count_line("Triangles"), time_line("DynamicLighting"), count_line("DynamicLights")] },
    Section { title: "- LightMap ------", lines: &[time_line("Time"), count_line("Updates")] },
    Section { title: "- Projector -----", lines: &[time_line("Render"), count_line("Projectors"), count_line("Triangles")] },
    Section { title: "- Stencil -------", lines: &[time_line("Render"), count_line("Nodes"), count_line("Triangles")] },
    Section { title: "- Visibility ----", lines: &[time_line("Setup"), count_line("MaskTests"), count_line("MaskRejects"), count_line("BoxTests"), count_line("BoxRejects"), time_line("Traverse"), count_line("ScratchBytes")] },
    Section { title: "- Terrain ------", lines: &[time_line("Render"), count_line("Sectors"), count_line("Triangles"), count_line("DrawPrimitives")] },
    Section { title: "- DecoLayer ----", lines: &[time_line("Render"), count_line("Triangles"), count_line("Decorations")] },
    Section { title: "- Mesh ---------", lines: &[time_line("Skin"), time_line("Result"), time_line("LOD"), time_line("Pose"), time_line("Skel"), time_line("Rigid"), time_line("Draw")] },
    Section { title: "- Particle -----", lines: &[time_line("SpriteSetup"), count_line("Particles"), time_line("Render")] },
    Section { title: "- StaticMesh ---", lines: &[count_line("SortedSections"), count_line("SortedTriangles"), time_line("Sort"), count_line("Triangles"), count_line("Sections"), time_line("Render")] },
];

const GAME: [Section; 4] = [
    Section { title: "- Collision ----", lines: &[time_line("StaticMesh"), time_line("BSP"), time_line("Terrain")] },
    Section { title: "- Karma --------", lines: &[time_line("CollisionFar"), time_line("CollisionNear"), time_line("Dynamics")] },
    Section { title: "- Fluid  --------", lines: &[time_line("Simulate"), time_line("VertexGen"), time_line("Render")] },
    Section {
        title: "- Game ---------",
        lines: &[
            time_line("Script"),
            time_line("ScriptTick"),
            time_line("Actor").ours(StatTime::Actor),
            time_line("Path"),
            time_line("See"),
            time_line("Spawning"),
            time_line("Audio"),
            time_line("FPSPawn"),
            time_line("Net"),
            time_line("Particle"),
            time_line("Canvas"),
            time_line("Physics"),
            time_line("Move"),
            count_line("Move"),
            time_line("MLChecks"),
            time_line("MPChecks"),
            time_line("RenderData"),
            time_line("HUD PostRender").ours(StatTime::Hud),
            time_line("Interaction Pre"),
            time_line("Interaction Post"),
            time_line("AI Controller"),
        ],
    },
];

// Retail's render device lists these; a call count and its time share one line.
const HARDWARE: [Section; 1] = [Section {
    title: "- Hardware -----",
    lines: &[
        count_line("NumPrimitives"),
        count_line("NumSVPVertices"),
        count_line("NumTextures"),
        kilobytes("TextureBytes"),
        kilobytes("Total Resources"),
        calls("PushState"),
        calls("PopState"),
        calls("SetRenderTarget"),
        calls("SetMaterial"),
        calls("SetMaterialBlending"),
        calls("SetVertexStream"),
        calls("SetDynStream"),
        calls("SetIB"),
        calls("SetDynIB"),
        calls("DrawPrimitive"),
        calls("Lock"),
        calls("Unlock"),
        calls("Present"),
        calls("StateChanges"),
        calls("TextureChanges"),
        calls("TransformChanges"),
        calls("LightChanges"),
        calls("LightSet"),
        calls("Clear"),
        calls("DynVBLock"),
        count_line("DynVBDiscards"),
        kilobytes("DynVBBytes"),
        kilobytes("DynIBBytes"),
        count_line("NumVertexStreams"),
        count_line("NumIndexBuffers"),
        kilobytes("VertexStreamBytes"),
        kilobytes("IndexBufferBytes"),
        count_line("StreamSourceChanges"),
    ],
}];

// A game with no network connection never fills these, so retail's single player readout is all zeros too.
const NET: [Section; 1] = [Section {
    title: "- Net ----------",
    lines: &[
        count_line("Ping"),
        count_line("Channels"),
        in_out("Unorderd"),
        in_out("PacketLoss"),
        in_out("Packets"),
        in_out("Bunches"),
        in_out("Bytes"),
        count_line("Speed"),
        count_line("Reps"),
        count_line("RPC"),
        count_line("PV"),
    ],
}];

// The word retail's STAT NET toggles is the one the script names bShowAnimStats.
static READOUTS: [(Field<i32>, &[Section]); 4] = [
    (classes::Engine::bShowRenderStats, &RENDER),
    (classes::Engine::bShowGameStats, &GAME),
    (classes::Engine::bShowHardwareStats, &HARDWARE),
    (classes::Engine::bShowAnimStats, &NET),
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StatRow {
    Title(&'static str),
    Line(String),
}

pub(crate) fn stat_rows(shown: impl Fn(Field<i32>) -> bool, ms: impl Fn(StatTime) -> f32 + Copy) -> Vec<StatRow> {
    let sections = READOUTS.iter().filter(|(flag, _)| shown(*flag)).flat_map(|(_, sections)| sections.iter());
    sections.flat_map(|section| std::iter::once(StatRow::Title(section.title)).chain(section.lines.iter().map(move |line| StatRow::Line(line.text(ms))))).collect()
}

/// Rows run down from the top left with a gap before each title, and start a new column near the bottom.
pub(crate) struct StatFlow {
    x: f32,
    pub(crate) y: f32,
    bottom: f32,
}

impl StatFlow {
    pub(crate) fn new(height: f32) -> Self {
        Self { x: LEFT, y: TOP, bottom: height }
    }

    pub(crate) fn next(&mut self, row: &StatRow) -> [f32; 2] {
        if matches!(row, StatRow::Title(_)) {
            self.y += SECTION_GAP;
        }
        if self.bottom <= self.y + BOTTOM_ROOM {
            self.x += COLUMN_WIDTH;
            self.y = TOP;
        }
        [self.x, self.y]
    }
}

#[cfg(test)]
mod tests {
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
}
