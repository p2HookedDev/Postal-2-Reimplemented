use super::{Ini, Loader, Vm, fixture_vm};
use crate::Value::{Object, Str};
use crate::classes::PlayerController;
use crate::ObjectId;
use p2_test_package::{PackageBuilder, PropertyType as Ty};
use std::sync::Arc;

const PACKAGE: &str = "Fixture";
const PLAYER: &str = "Player";
const CONTROLLER: &str = "PlayerController";
const VIEWPORT: &str = "Viewport";
const GAME: &str = "GameInfo";
const RESET: &str = "ResetKeyboard";
const COPY: &str = "CopyToClipboard";
const PASTE: &str = "PasteFromClipboard";

fn local_players(tag: &str) -> (Vm<Arc<Loader>>, [ObjectId; 4]) {
    let mut p = PackageBuilder::new(PACKAGE);
    let controller = p.class(CONTROLLER, None);
    p.property(controller, PLAYER, Ty::Object, 0);
    let player = p.class(PLAYER, None);
    p.class(VIEWPORT, Some(player));
    p.class(GAME, None);
    let mut vm = fixture_vm(&p, tag);
    let ids = [CONTROLLER, PLAYER, VIEWPORT, GAME].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    (vm, ids)
}

#[test]
fn keyboard_reset_requires_a_viewport_and_rebinds_the_default_keys() {
    const CUSTOM: &str = "Fire";
    let (mut vm, [controller, player, viewport, _]) = local_players("keyboard-reset");
    let defaults = vm.loader.system_dir().join(crate::config::DEF_USER_INI);
    std::fs::write(defaults, "[Engine.Input]\nW=Jump\n").unwrap();
    vm.host.configs.enums.insert(crate::client::INPUT_KEYS.to_owned(), ["IK_None", "IK_W"].map(str::to_owned).into());
    vm.add_config("User", Ini::parse("[Engine.Input]\nW=Fire\n"));
    assert_eq!(vm.key_binding("w"), Some(CUSTOM));
    for (receiver, expected) in [(None, CUSTOM), (Some(player), CUSTOM), (Some(viewport), "Jump")] {
        assert!(vm.store.set(controller, PlayerController::Player, Object(receiver)));
        assert_eq!(vm.call_native(RESET, Some(controller), &mut []).unwrap(), None);
        assert_eq!(vm.key_binding("w"), Some(expected));
    }
}

#[test]
fn clipboard_round_trips_text_and_local_network_queries_write_empty_strings() {
    let (mut vm, [controller, player, viewport, game]) = local_players("local-player");
    for text in ["first\nsecond", "Žodis", ""] {
        assert_eq!(vm.call_native(COPY, Some(controller), &mut [Str(text.into())]).unwrap(), None);
        assert_eq!(vm.call_native(PASTE, Some(controller), &mut []).unwrap(), Some(Str(text.into())));
    }
    for receiver in [None, Some(player), Some(viewport)] {
        assert!(vm.store.set(controller, PlayerController::Player, Object(receiver)));
        assert_eq!(vm.call_native("GetPlayerNetworkAddress", Some(controller), &mut []).unwrap(), Some(Str("".into())));
    }
    assert_eq!(vm.call_native("GetNetworkNumber", Some(game), &mut []).unwrap(), Some(Str("".into())));
}
