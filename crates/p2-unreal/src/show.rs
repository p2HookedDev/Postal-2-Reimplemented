pub use p2_handoff::{RenderMode, SHOW_ACTORS, SHOW_CORONAS, SHOW_FOG, SHOW_PARTICLES, SHOW_SKY, SHOW_TERRAIN, show_bit_on};

use crate::native::Field;
use crate::{Error, LoaderRef, Value, Vm};
use crate::classes;

pub(crate) const PLAYER_SHOW_FLAGS: u32 = 0x19a6_680c;
pub(crate) const PLAYER_REND_MAP: i32 = 5;
pub(crate) const SHOW_STATIC_MESHES: u32 = 0x4000;
pub(crate) const SHOW_FLUID: u32 = 0x0800_0000;
/// Either bit lets `CullDistance` and `CullTag` hide an actor.
pub(crate) const SHOW_CULLED: u32 = 0x2800;

const SHOW_WORDS: [(&str, u32); 14] = [
    ("actors", SHOW_ACTORS),
    ("actorinfo", 0x0200_0000),
    ("staticmeshes", SHOW_STATIC_MESHES),
    ("terrain", SHOW_TERRAIN),
    ("fog", SHOW_FOG),
    ("sky", SHOW_SKY),
    ("coronas", SHOW_CORONAS),
    ("particles", SHOW_PARTICLES),
    ("bsp", 0x0100_0000),
    ("radii", 0x2),
    ("fluid", SHOW_FLUID),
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
#[path = "../../p2-tests/unit/p2-unreal/show.rs"]
mod tests;
