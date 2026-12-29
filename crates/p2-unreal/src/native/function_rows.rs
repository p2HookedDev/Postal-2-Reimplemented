#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Network,
    Editor,
    Script,
    Missing(&'static str),
    Stub(&'static str),
}

const ACTOR: &str = "Actor";
const CONTROLLER: &str = "Controller";
const FPS_PAWN: &str = "FPSPawn";
const GAME_INFO: &str = "GameInfo";
const HUD: &str = "HUD";
const INTERACTION: &str = "Interaction";
const INTERACTION_MASTER: &str = "InteractionMaster";
const LEVEL_INFO: &str = "LevelInfo";
const KVEHICLE: &str = "KVehicle";
const PAWN: &str = "Pawn";
const PLAYER_CONTROLLER: &str = "PlayerController";
const STATIONARY_WEAPONS: &str = "StationaryWeapons";
const WARP_ZONE_INFO: &str = "WarpZoneInfo";

const CLIENT_MESSAGE: &str = "ClientMessage";
const RENDER_OVERLAYS: &str = "RenderOverlays";

// A native event can be invoked from bytecode as well as sent by the host.
pub const NOT_ROUTED: &[(&str, &str, Why)] = &[
    ("Commandlet", "Main", Why::Editor),
    (ACTOR, "DemoPlaySound", Why::Network),
];

pub const EVENTS_SENT_BY_NAME: &[&str] = &[
    "AddInteraction",
    "Desireability",
    "DetailChange",
    "Generate",
    "Login",
    "NotReachableBy",
    "PlayerCalcView",
    "PostLogin",
    "Process_KeyEvent",
    "Process_KeyType",
    "Process_Message",
    "Process_PostRender",
    "Process_PreRender",
    "Process_Tick",
];

pub const EVENTS_NOT_SENT: &[(&str, &str, Why)] = &[
    ("Fluid", RENDER_OVERLAYS, Why::Script),
    ("Commandlet", "Main", Why::Editor),
    (ACTOR, "BeginEvent", Why::Script),
    (ACTOR, "BroadcastLocalizedMessage", Why::Script),
    (ACTOR, "DemoPlaySound", Why::Network),
    (ACTOR, "EndEvent", Why::Script),
    (ACTOR, "FinishedInterpolation", Why::Script),
    (ACTOR, "KilledBy", Why::Script),
    (ACTOR, "PostTeleport", Why::Script),
    (ACTOR, "PreTeleport", Why::Script),
    (ACTOR, "TornOff", Why::Network),
    (ACTOR, "Trigger", Why::Script),
    (ACTOR, "UnTrigger", Why::Script),
    (ACTOR, "UsedBy", Why::Script),
    ("Console", "Message", Why::Script),
    (CONTROLLER, RENDER_OVERLAYS, Why::Script),
    (GAME_INFO, "Broadcast", Why::Network),
    (GAME_INFO, "BroadcastLocalized", Why::Script),
    (GAME_INFO, "GameEnding", Why::Script),
    (GAME_INFO, "GetBeaconText", Why::Script),
    (GAME_INFO, "PreLogin", Why::Network),
    (HUD, "ShowUpgradeMenu", Why::Script),
    (INTERACTION, "ConnectFailure", Why::Network),
    (INTERACTION_MASTER, "RemoveInteraction", Why::Script),
    (INTERACTION_MASTER, "SetFocusTo", Why::Script),
    ("Inventory", RENDER_OVERLAYS, Why::Script),
    (KVEHICLE, "KDriverEnter", Why::Script),
    (KVEHICLE, "KDriverLeave", Why::Script),
    (LEVEL_INFO, "ServerTravel", Why::Network),
    (LEVEL_INFO, "SteamStatsReady", Why::Stub("retail sends it when Steam's stats arrive; we have no Steam client, so none ever arrive")),
    ("NavigationPoint", "Accept", Why::Script),
    (PAWN, CLIENT_MESSAGE, Why::Script),
    (PAWN, "SetAnimAction", Why::Script),
    (PAWN, "StopPlayFiring", Why::Script),
    (PLAYER_CONTROLLER, "ClientTravel", Why::Script),
    (PLAYER_CONTROLLER, "ReceiveLocalizedMessage", Why::Script),
    (PLAYER_CONTROLLER, "TeamMessage", Why::Script),
    (STATIONARY_WEAPONS, "Activated", Why::Network),
    (STATIONARY_WEAPONS, "Deactivated", Why::Network),
    (WARP_ZONE_INFO, "ForceGenerate", Why::Script),
    ("Weapon", RENDER_OVERLAYS, Why::Script),
    ("WeaponAttachment", "ThirdPersonEffects", Why::Network),
    ("FPSController", "ReviveFromStasis", Why::Script),
    ("FPSGameInfo", RENDER_OVERLAYS, Why::Script),
    (FPS_PAWN, "RotateTowards", Why::Script),
];

#[cfg(test)]
mod tests {
    use p2_script::flags::FUNC_EVENT;

    use super::{EVENTS_NOT_SENT, EVENTS_SENT_BY_NAME, NOT_ROUTED, Why};
    use crate::native::{FUNCTIONS, NativeFunction};
    use crate::interp::is_native_declaration;
    use crate::native_id::{Native, NativeGroup};
    use crate::states::EVENT_NAMES;

    fn listed(rows: &[(&str, &str, Why)], function: &NativeFunction) -> bool {
        rows.iter().any(|&(class, name, _)| class.eq_ignore_ascii_case(function.class) && name.eq_ignore_ascii_case(function.name))
    }

    #[test]
    fn every_native_name_has_a_declaration_or_is_a_string_assignment_extension() {
        let declarations: Vec<_> = FUNCTIONS.iter().filter(|f| is_native_declaration(f.index, f.flags)).collect();
        for &native in Native::ALL {
            let name = format!("{native:?}");
            let declared = declarations.iter().any(|f| f.name.eq_ignore_ascii_case(&name));
            let extension = matches!(native, Native::ConcatEqual_StrStr | Native::AtEqual_StrStr);
            assert_ne!(declared, extension, "review the declaration for {name}");
        }
    }

    #[test]
    fn every_retail_native_routes_or_says_why() {
        assert!(!FUNCTIONS.is_empty(), "native/functions.rs is empty: regenerate it with p2-dump --gen-native-functions");
        let mut indices = std::collections::BTreeMap::new();
        let declarations = || FUNCTIONS.iter().filter(|f| is_native_declaration(f.index, f.flags));
        for f in declarations() {
            if f.index != 0 {
                let previous = indices.insert(f.index, (f.class, f.name));
                assert!(previous.is_none(), "duplicate native index {} for {}.{} and {previous:?}", f.index, f.class, f.name);
            }
            let Some(native) = Native::of(f.class, f.name) else {
                assert!(listed(NOT_ROUTED, f), "no route or reason for {}.{}.{}", f.package, f.class, f.name);
                continue;
            };
            assert_eq!(matches!(native.group(), NativeGroup::Iterator(_)), f.flags & p2_script::flags::FUNC_ITERATOR != 0, "{}.{}", f.class, f.name);
        }
        for &(class, name, why) in NOT_ROUTED {
            assert!(declarations().any(|f| f.class == class && f.name == name), "{class}.{name} is not a retail native");
            assert!(matches!(why, Why::Stub(_)) || Native::from_name(name).is_none(), "{class}.{name} has a route, review the exception");
            assert!(!matches!(why, Why::Stub(_)) || Native::from_name(name).is_some(), "{class}.{name} is a stub with no route");
        }
    }

    #[test]
    fn every_retail_event_is_sent_or_says_why() {
        let unsent: Vec<_> = FUNCTIONS
            .iter()
            .filter(|f| f.flags & FUNC_EVENT != 0)
            .filter(|f| !EVENT_NAMES.iter().chain(EVENTS_SENT_BY_NAME).any(|name| name.eq_ignore_ascii_case(f.name)))
            .filter(|f| !listed(EVENTS_NOT_SENT, f))
            .map(|f| format!("{}.{}", f.class, f.name))
            .collect();
        assert!(unsent.is_empty(), "retail events we never send and give no reason for: {unsent:?}");
        for &(class, name, why) in EVENTS_NOT_SENT {
            assert!(FUNCTIONS.iter().any(|f| f.class.eq_ignore_ascii_case(class) && f.name.eq_ignore_ascii_case(name) && f.flags & FUNC_EVENT != 0), "{class}.{name} is not a retail event");
            let sent = EVENT_NAMES.iter().any(|sent| sent.eq_ignore_ascii_case(name));
            assert!(!(sent && matches!(why, Why::Missing(_))), "{class}.{name} is sent yet listed as missing");
        }
        for name in EVENTS_SENT_BY_NAME {
            assert!(FUNCTIONS.iter().any(|f| f.flags & FUNC_EVENT != 0 && f.name.eq_ignore_ascii_case(name)), "{name} is not a retail event");
        }
    }
}
