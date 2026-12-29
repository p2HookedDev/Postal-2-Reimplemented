pub use p2_handoff::{CameraEffect, Flash, MotionBlur, Overlay, ScreenEffects, Title};

use crate::enums::ERenderStyle;
use crate::interp::{float, int};
use crate::{Kind, LoaderRef, ObjectId, Prop, Vm};
use crate::classes;

pub(crate) const FLASH_SCALE: [&str; 2] = ["FlashScale", "X"];
pub(crate) const COLOR_CHANNELS: [&str; 4] = ["R", "G", "B", "A"];
const OVERLAY_COLOR: &str = "OverlayColor";

impl<L: LoaderRef> Vm<L> {
    pub fn screen_effects(&self, controller: ObjectId) -> ScreenEffects {
        let stack = self.store.object_list(controller, classes::PlayerController::CameraEffects);
        let first = stack.iter().rposition(|&effect| self.store.read_or(effect, classes::CameraEffect::FinalEffect, false)).unwrap_or(0);
        let effects = stack[first..].iter().filter_map(|&effect| self.camera_effect(effect)).collect();
        let scale = self.store.get_path(controller, &FLASH_SCALE).as_ref().map_or(1.0, float).clamp(0.0, 1.0);
        let flash = (self.host.configs.screen_flashes() && scale < 1.0).then(|| Flash {
            colour: <[f32; 3]>::from(self.store.vector(controller, classes::PlayerController::FlashFog)).map(|channel| channel.clamp(0.0, 1.0)),
            alpha: 1.0 - scale,
        });
        ScreenEffects { effects, flash }
    }

    fn camera_effect(&self, effect: ObjectId) -> Option<CameraEffect> {
        let kind = [Kind::MotionBlur, Kind::CameraTitle, Kind::CameraOverlay].into_iter().find(|&kind| self.store.is_a(effect, kind))?;
        let alpha = self.store.read_or(effect, classes::CameraEffect::Alpha, 0.0);
        if kind == Kind::MotionBlur {
            return Some(CameraEffect::MotionBlur(MotionBlur { blur_alpha: self.store.read_or(effect, classes::MotionBlur::BlurAlpha, 0u8), alpha }));
        }
        let channel = |name: &str| self.store.get_path(effect, &[OVERLAY_COLOR, name]).map_or(0, |v| int(&v) as u8);
        let material = self.store.object(self.store.read_or(effect, classes::CameraOverlay::OverlayMaterial, None)?).path.clone();
        let colour = COLOR_CHANNELS.map(channel);
        if kind == Kind::CameraOverlay {
            return Some(CameraEffect::Overlay(Overlay { material, colour, alpha }));
        }
        Some(CameraEffect::Title(Title {
            material,
            colour,
            size: self.store.read_or(effect, Prop::OverlaySizeFactor, 0.0),
            cinematics_ratio: self.cinematics(),
            at: [self.store.read_or(effect, Prop::OverlayXPos, 0.0), self.store.read_or(effect, Prop::OverlayYPos, 0.0)],
            style: ERenderStyle::from_byte(self.store.read_or(effect, Prop::OverlayStyle, 0u8)),
            alpha,
        }))
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/screen.rs"]
mod tests;
