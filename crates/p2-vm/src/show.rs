use crate::native::Field;
use crate::{Error, LoaderRef, Value, Vm};
use crate::classes;

/// What a new player controller's `ShowFlags` hold.
pub(crate) const PLAYER_SHOW_FLAGS: u32 = 0x19a6_680c;
/// What a new player controller's `RendMap` holds: the lit mode.
pub(crate) const PLAYER_REND_MAP: i32 = 5;
pub const SHOW_ACTORS: u32 = 0x8;
pub const SHOW_SKY: u32 = 0x4;
pub const SHOW_TERRAIN: u32 = 0x0002_0000;
pub const SHOW_FOG: u32 = 0x0004_0000;
pub const SHOW_CORONAS: u32 = 0x0020_0000;
pub const SHOW_PARTICLES: u32 = 0x0080_0000;

/// Whether the viewer's `ShowFlags` let `bit`'s things be drawn; with no viewer everything is.
pub fn show_bit_on(flags: Option<u32>, bit: u32) -> bool {
    flags.is_none_or(|flags| flags & bit != 0)
}

const SHOW_WORDS: [(&str, u32); 14] = [
    ("actors", SHOW_ACTORS),
    ("actorinfo", 0x0200_0000),
    ("staticmeshes", 0x4000),
    ("terrain", SHOW_TERRAIN),
    ("fog", SHOW_FOG),
    ("sky", SHOW_SKY),
    ("coronas", SHOW_CORONAS),
    ("particles", SHOW_PARTICLES),
    ("bsp", 0x0100_0000),
    ("radii", 0x2),
    ("fluid", 0x0800_0000),
    ("projectors", 0x1000_0000),
    ("fallbackmaterials", 0x2000_0000),
    ("antiportals", 0x8000_0000),
];

#[derive(Clone, Copy)]
enum Stat {
    Toggle(Field<i32>),
    Set(&'static [Field<i32>], i32),
}

const STAT_ALL: [Field<i32>; 8] = [
    classes::Engine::bShowNetStats,
    classes::Engine::bShowFrameRate,
    classes::Engine::bShowRenderStats,
    classes::Engine::bShowHardwareStats,
    classes::Engine::bShowMatineeStats,
    classes::Engine::bShowGameStats,
    classes::Engine::bShowAudioStats,
    classes::Engine::bShowAnimStats,
];

const STAT_DEFAULT: [Field<i32>; 8] = [
    classes::Engine::bShowNetStats,
    classes::Engine::bShowRenderStats,
    classes::Engine::bShowHardwareStats,
    classes::Engine::bShowMatineeStats,
    classes::Engine::bShowGameStats,
    classes::Engine::bShowAudioStats,
    classes::Engine::bShowAnimStats,
    classes::Engine::bShowHistograph,
];

// Retail's ANIM toggles the net flag and NET the anim flag.
const STAT_WORDS: [(&str, Stat); 14] = [
    ("anim", Stat::Toggle(classes::Engine::bShowNetStats)),
    ("default", Stat::Set(&STAT_DEFAULT, 0)),
    ("reset", Stat::Set(&STAT_DEFAULT, 0)),
    ("fps", Stat::Toggle(classes::Engine::bShowFrameRate)),
    ("render", Stat::Toggle(classes::Engine::bShowRenderStats)),
    ("hardware", Stat::Toggle(classes::Engine::bShowHardwareStats)),
    ("game", Stat::Toggle(classes::Engine::bShowGameStats)),
    ("histograph", Stat::Toggle(classes::Engine::bShowHistograph)),
    ("xboxmem", Stat::Toggle(classes::Engine::bShowXboxMemStats)),
    ("matinee", Stat::Toggle(classes::Engine::bShowMatineeStats)),
    ("audio", Stat::Toggle(classes::Engine::bShowAudioStats)),
    ("net", Stat::Toggle(classes::Engine::bShowAnimStats)),
    ("all", Stat::Set(&STAT_ALL, 1)),
    ("none", Stat::Set(&STAT_ALL, 0)),
];

/// How retail's viewport draws for the viewer's `RendMap`, which `RMODE n` sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderMode {
    Wire,
    Unlit,
    Lit,
    LightingOnly,
    DepthComplexity,
}

impl RenderMode {
    /// Retail's ortho views (13 to 15) draw as wire from the eye here; its editor browser views and BSP-less wire are left out.
    pub fn of(rend_map: i32) -> Self {
        match rend_map {
            1 | 13..=15 => Self::Wire,
            5 | 30 => Self::Lit,
            7 => Self::LightingOnly,
            8 => Self::DepthComplexity,
            _ => Self::Unlit,
        }
    }
}

/// The first word of `text`, as retail's command parser reads it: leading blanks skipped, letters and digits only.
fn first_word(text: &str) -> &str {
    let text = text.trim_start();
    &text[..text.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(text.len())]
}

impl<L: LoaderRef> Vm<L> {
    pub fn viewer_show_flags(&self) -> Option<u32> {
        self.player().map(|viewer| self.store.read_or(viewer, classes::PlayerController::ShowFlags, 0i32).cast_unsigned())
    }

    pub fn viewer_render_mode(&self) -> Option<RenderMode> {
        self.player().map(|viewer| RenderMode::of(self.store.read_or(viewer, classes::PlayerController::RendMap, 0)))
    }

    pub(crate) fn shows(&self, viewer: crate::ObjectId, bit: u32) -> bool {
        self.store.read_or(viewer, classes::PlayerController::ShowFlags, 0i32).cast_unsigned() & bit != 0
    }

    /// The viewport actor's `ShowFlags` changed by `change`, in a standalone game only.
    fn change_show_flags(&mut self, change: impl FnOnce(u32) -> u32) {
        let Some(viewer) = self.player() else { return };
        let level = self.store.read_or(viewer, classes::Actor::Level, None);
        if level.is_some_and(|level| self.store.read_or(level, classes::LevelInfo::NetMode, 0u8) != crate::enums::ENetMode::Standalone as u8) {
            return;
        }
        let flags = change(self.store.read_or(viewer, classes::PlayerController::ShowFlags, 0i32).cast_unsigned());
        self.store.set(viewer, classes::PlayerController::ShowFlags, Value::Int(flags.cast_signed()));
    }

    pub(crate) fn show_command(&mut self, rest: &str) {
        let word = first_word(rest);
        if let Some(&(_, bit)) = SHOW_WORDS.iter().find(|(name, _)| name.eq_ignore_ascii_case(word)) {
            self.change_show_flags(|flags| flags ^ bit);
        }
    }

    pub(crate) fn show_actors(&mut self, shown: bool) {
        self.change_show_flags(|flags| if shown { flags | SHOW_ACTORS } else { flags & !SHOW_ACTORS });
    }

    /// Whether `STAT <word>` named a word retail knows.
    pub(crate) fn stat_command(&mut self, rest: &str) -> Result<bool, Error> {
        let word = first_word(rest);
        let Some(&(_, stat)) = STAT_WORDS.iter().find(|(name, _)| name.eq_ignore_ascii_case(word)) else { return Ok(false) };
        let engine = self.engine()?;
        match stat {
            Stat::Toggle(field) => {
                let on = self.store.read_or(engine, field, 0) == 0;
                self.store.set(engine, field, Value::Int(i32::from(on)));
            }
            Stat::Set(fields, value) => {
                for &field in fields {
                    self.store.set(engine, field, Value::Int(value));
                }
            }
        }
        Ok(true)
    }

    /// The frame rate text and colour retail's stats readout draws, when `STAT FPS` is on.
    pub(crate) fn frame_rate_readout(&self, frame_seconds: f32) -> Option<(String, [u8; 4])> {
        let engine = self.host.client.engine?;
        if self.store.read_or(engine, classes::Engine::bShowFrameRate, 0) == 0 {
            return None;
        }
        Some(frame_rate_text(frame_seconds))
    }
}

fn frame_rate_text(frame_seconds: f32) -> (String, [u8; 4]) {
    let rate = if frame_seconds == 0.0 { 0 } else { (1.0 / frame_seconds) as i32 };
    let color = match rate {
        ..30 => [255, 0, 0, 255],
        30..60 => [255, 255, 0, 255],
        _ => [0, 255, 0, 255],
    };
    (format!("{} FPS", rate.cast_unsigned()), color)
}

#[cfg(test)]
mod tests {
    use p2_package::Loader;

    use crate::{Value, Vm, classes};

    #[test]
    fn words_end_at_the_first_character_that_is_not_a_letter_or_digit() {
        assert_eq!(super::first_word("  Actors now"), "Actors");
        assert_eq!(super::first_word("fps;"), "fps");
        assert_eq!(super::first_word(""), "");
    }

    #[test]
    fn a_cleared_bit_hides_its_things_and_no_viewer_hides_nothing() {
        assert!(super::show_bit_on(None, super::SHOW_SKY));
        assert!(super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS), super::SHOW_FOG));
        assert!(!super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS & !super::SHOW_CORONAS), super::SHOW_CORONAS));
        assert!(super::show_bit_on(Some(super::PLAYER_SHOW_FLAGS & !super::SHOW_CORONAS), super::SHOW_PARTICLES));
    }

    #[test]
    fn rend_map_values_pick_retails_render_modes() {
        use super::RenderMode;
        assert_eq!([1, 13, 15].map(RenderMode::of), [RenderMode::Wire; 3]);
        assert_eq!([5, 30].map(RenderMode::of), [RenderMode::Lit; 2]);
        assert_eq!(RenderMode::of(7), RenderMode::LightingOnly);
        assert_eq!(RenderMode::of(8), RenderMode::DepthComplexity);
        assert_eq!([0, 2, 3, 4, 6].map(RenderMode::of), [RenderMode::Unlit; 5]);
    }

    #[test]
    fn the_frame_rate_is_red_under_30_yellow_under_60_else_green() {
        assert_eq!(super::frame_rate_text(1.0 / 16.0), ("16 FPS".to_owned(), [255, 0, 0, 255]));
        assert_eq!(super::frame_rate_text(1.0 / 32.0), ("32 FPS".to_owned(), [255, 255, 0, 255]));
        assert_eq!(super::frame_rate_text(1.0 / 128.0), ("128 FPS".to_owned(), [0, 255, 0, 255]));
        assert_eq!(super::frame_rate_text(0.0), ("0 FPS".to_owned(), [255, 0, 0, 255]));
    }

    fn fixture(name: &str) -> Vm<std::sync::Arc<Loader>> {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Engine");
        let engine = package.class("GameEngine", None);
        for field in ["bShowFrameRate", "bShowRenderStats", "bShowHardwareStats", "bShowGameStats", "bShowAnimStats", "bShowNetStats", "bShowHistograph", "bShowXboxMemStats", "bShowMatineeStats", "bShowAudioStats"] {
            package.property(engine, field, PropertyType::Int, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "Level", PropertyType::Object, 0);
        let controller = package.class("PlayerController", Some(actor));
        package.property(controller, "ShowFlags", PropertyType::Int, 0);
        let level = package.class("LevelInfo", None);
        package.property(level, "NetMode", PropertyType::Byte, 0);
        let dir = package.write_to_temp(name).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(std::sync::Arc::new(loader))
    }

    fn command<L: crate::LoaderRef>(vm: &mut Vm<L>, text: &str) {
        vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]).unwrap();
    }

    #[test]
    fn stat_words_toggle_set_and_clear_the_engine_flags() {
        let mut vm = fixture("stat-words");
        let flag = |vm: &Vm<std::sync::Arc<Loader>>, field: crate::native::Field<i32>| vm.host.client.engine.map(|engine| vm.store.read_or(engine, field, 0));
        assert_eq!(vm.frame_rate_readout(0.5), None);
        command(&mut vm, "STAT FPS");
        assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(1));
        assert_eq!(vm.frame_rate_readout(0.5), Some(("2 FPS".to_owned(), [255, 0, 0, 255])));
        command(&mut vm, "stat net");
        assert_eq!(flag(&vm, classes::Engine::bShowAnimStats), Some(1));
        command(&mut vm, "STAT ALL");
        assert_eq!(flag(&vm, classes::Engine::bShowNetStats), Some(1));
        assert_eq!(flag(&vm, classes::Engine::bShowHistograph), Some(0));
        command(&mut vm, "STAT HISTOGRAPH");
        command(&mut vm, "STAT XBOXMEM");
        command(&mut vm, "STAT RESET");
        assert_eq!(flag(&vm, classes::Engine::bShowHistograph), Some(0));
        assert_eq!(flag(&vm, classes::Engine::bShowXboxMemStats), Some(1));
        assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(1));
        command(&mut vm, "STAT NONE");
        assert_eq!(flag(&vm, classes::Engine::bShowFrameRate), Some(0));
        assert!(!vm.stat_command(" nosuch").unwrap());
    }

    #[test]
    fn show_words_flip_the_viewers_bits_in_a_standalone_game_only() {
        let mut vm = fixture("show-words");
        let class = vm.find_class("Engine", "PlayerController").unwrap();
        let viewer = vm.new_object(class, None);
        let level_class = vm.find_class("Engine", "LevelInfo").unwrap();
        let level = vm.new_object(level_class, None);
        vm.store.set(viewer, classes::Actor::Level, Value::Object(Some(level)));
        vm.set_player(viewer).unwrap();
        let flags = |vm: &Vm<std::sync::Arc<Loader>>| vm.store.read_or(viewer, classes::PlayerController::ShowFlags, 0i32).cast_unsigned();
        command(&mut vm, "SHOW Coronas");
        assert_eq!(flags(&vm), 0x0020_0000);
        command(&mut vm, "SHOWACTORS");
        assert!(vm.shows(viewer, super::SHOW_ACTORS));
        command(&mut vm, "show antiportals");
        assert_eq!(flags(&vm), 0x8020_0008);
        command(&mut vm, "HIDEACTORS");
        command(&mut vm, "SHOW CORONAS");
        assert_eq!(flags(&vm), 0x8000_0000);
        vm.store.set(level, classes::LevelInfo::NetMode, Value::Byte(3));
        command(&mut vm, "SHOW SKY");
        assert_eq!(flags(&vm), 0x8000_0000);
    }
}
