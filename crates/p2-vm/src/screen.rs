use crate::enums::ERenderStyle;
use crate::interp::{float, int};
use crate::{Kind, LoaderRef, ObjectId, Prop, Vm};
use crate::classes;

pub(crate) const FLASH_SCALE: [&str; 2] = ["FlashScale", "X"];
pub(crate) const COLOR_CHANNELS: [&str; 4] = ["R", "G", "B", "A"];
const OVERLAY_COLOR: &str = "OverlayColor";

/// What retail draws over the player's view after the world, in order: the camera effects, then the flash.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScreenEffects {
    pub effects: Vec<CameraEffect>,
    pub flash: Option<Flash>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flash {
    pub colour: [f32; 3],
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CameraEffect {
    MotionBlur(MotionBlur),
    Overlay(Overlay),
    Title(Title),
}

/// The material stretched over the whole screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub material: String,
    pub colour: [u8; 4],
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlur {
    pub blur_alpha: u8,
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub material: String,
    pub colour: [u8; 4],
    pub size: f32,
    pub at: [f32; 2],
    pub style: Option<ERenderStyle>,
    pub alpha: f32,
}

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
            at: [self.store.read_or(effect, Prop::OverlayXPos, 0.0), self.store.read_or(effect, Prop::OverlayYPos, 0.0)],
            style: ERenderStyle::from_byte(self.store.read_or(effect, Prop::OverlayStyle, 0u8)),
            alpha,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2_test_package::{PackageBuilder, PropertyType};

    use super::*;
    use crate::Value;

    #[test]
    fn effects_below_the_last_final_one_are_not_drawn() {
        let mut package = PackageBuilder::new("Fixture");
        let effect = package.class("CameraEffect", None);
        package.property(effect, "Alpha", PropertyType::Float, 0);
        package.property(effect, "FinalEffect", PropertyType::Bool, 0);
        let blur = package.class("MotionBlur", Some(effect));
        package.property(blur, "BlurAlpha", PropertyType::Byte, 0);
        let controller = package.class("PlayerController", None);
        package.array_property(controller, "CameraEffects", PropertyType::Object, 0);
        let dir = package.write_to_temp("screen-effects").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let [blur, controller] = ["MotionBlur", "PlayerController"].map(|name| vm.find_class("Fixture", name).unwrap());
        let player = vm.new_object(controller, None);
        let stack = [10, 20, 30].map(|blur_alpha| {
            let effect = vm.new_object(blur, None);
            vm.store.set(effect, classes::MotionBlur::BlurAlpha, Value::Byte(blur_alpha));
            vm.store.set(effect, classes::CameraEffect::Alpha, Value::Float(1.0));
            effect
        });
        vm.store.set(player, classes::PlayerController::CameraEffects, Value::Array(stack.iter().map(|&effect| Value::Object(Some(effect))).collect()));
        let drawn = |vm: &Vm<Arc<p2_package::Loader>>| {
            vm.screen_effects(player).effects.iter().map(|effect| if let CameraEffect::MotionBlur(blur) = effect { blur.blur_alpha } else { 0 }).collect::<Vec<_>>()
        };
        assert_eq!(drawn(&vm), [10, 20, 30]);
        vm.store.set(stack[1], classes::CameraEffect::FinalEffect, Value::Bool(true));
        assert_eq!(drawn(&vm), [20, 30]);
    }
}
