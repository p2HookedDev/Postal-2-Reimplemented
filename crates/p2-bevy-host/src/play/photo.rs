use bevy::ecs::prelude::{MessageWriter, ResMut};
use p2_unreal::{LoaderRef, ObjectId, Vm, ini_truthy};

use super::{Play, PlayWorld};
use p2_host::settings::{MODERN_PHOTO_ACTIVE, MODERN_PHOTO_HIDE_PLAYER};
use p2_render::post::photo::ScreenshotRequest;
use p2_unreal::classes;

pub(crate) fn photo_active<L: LoaderRef>(vm: &mut Vm<L>) -> bool {
    ini_truthy(&vm.get_command(MODERN_PHOTO_ACTIVE))
}

pub(crate) fn clear_photo_active<L: LoaderRef>(vm: &mut Vm<L>) {
    if photo_active(vm) {
        vm.set_command(&format!("{MODERN_PHOTO_ACTIVE} 0")).ok();
    }
}

#[derive(Clone, Copy)]
pub(super) struct PhotoMode {
    pub(super) active: bool,
    hide_player: bool,
}

impl PhotoMode {
    pub(super) fn read<L: LoaderRef>(vm: &mut Vm<L>) -> Self {
        let active = photo_active(vm);
        Self { active, hide_player: active && ini_truthy(&vm.get_command(MODERN_PHOTO_HIDE_PLAYER)) }
    }

    pub(super) fn hidden_pawn<L: LoaderRef>(self, vm: &Vm<L>) -> Option<ObjectId> {
        if !self.hide_player {
            return None;
        }
        vm.store.read_or(vm.player()?, classes::Controller::Pawn, None)
    }
}

pub(super) fn request_screenshot(mut play: ResMut<Play>, mut shots: MessageWriter<ScreenshotRequest>) {
    if play.world_mut().is_some_and(PlayWorld::take_screenshot) {
        shots.write(ScreenshotRequest);
    }
}
