//! The retail natives and events we do not handle, each with its reason; every other one is routed or sent.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Only network play uses it.
    Network,
    /// Only the editor or the command-line tools use it.
    Editor,
    /// Retail's C++ never sends this event; scripts call it, and our VM runs them.
    Script,
    /// What retail does that we do not.
    Missing(&'static str),
    /// What we do instead.
    Stub(&'static str),
}

const ACTOR: &str = "Actor";
const CANVAS: &str = "Canvas";
const CONTROLLER: &str = "Controller";
const FPS_PAWN: &str = "FPSPawn";
const GAME_INFO: &str = "GameInfo";
const HUD: &str = "HUD";
const INTERACTION: &str = "Interaction";
const INTERACTION_MASTER: &str = "InteractionMaster";
const INTERNET_LINK: &str = "InternetLink";
const LEVEL_INFO: &str = "LevelInfo";
const KVEHICLE: &str = "KVehicle";
const PAWN: &str = "Pawn";
const PLAYER_CONTROLLER: &str = "PlayerController";
const PLAYER_INPUT: &str = "PlayerInput";
const SCRIPTED_TEXTURE: &str = "ScriptedTexture";
const STATIONARY_WEAPONS: &str = "StationaryWeapons";
const TCP_LINK: &str = "TcpLink";
const UDP_LINK: &str = "UdpLink";
const WARP_ZONE_INFO: &str = "WarpZoneInfo";
const WEB_REQUEST: &str = "WebRequest";
const WEB_RESPONSE: &str = "WebResponse";

const BIND_PORT: &str = "BindPort";
const CLIENT_MESSAGE: &str = "ClientMessage";
const DRAW_3D_LINE: &str = "Draw3DLine";
const POST_TOUCH: &str = "PostTouch";
const READ_BINARY: &str = "ReadBinary";
const READ_TEXT: &str = "ReadText";
const RECEIVED_BINARY: &str = "ReceivedBinary";
const RECEIVED_LINE: &str = "ReceivedLine";
const RECEIVED_TEXT: &str = "ReceivedText";
const RENDER_OVERLAYS: &str = "RenderOverlays";
const SEND_BINARY: &str = "SendBinary";
const SEND_TEXT: &str = "SendText";
const WORLD_TO_SCREEN: &str = "WorldToScreen";

const TEXTURE_CANVAS: &str = "draws into the scripted texture's own canvas";
const TO_SCREEN: &str = "projects a world point to the screen";
const NOTHING: &str = "nothing";
const NO_CACHE: &str = "false: there is no download cache";
const COUNTED_MISSING: &str = "nothing; counted as a missing native";
const AFTER_TOUCH: &str = "runs after the physics step for an actor a touch queued";
const WARP_LINK: &str = "links the warp zone to its partner";
const PAWN_ANIMATION: &str = "the native pawn asks the script for its movement state and animation";

/// Keyed by (declaring class, function name). A `Stub` keeps its route; any other reason leaves the function unbound.
pub const NOT_ROUTED: &[(&str, &str, Why)] = &[
    ("Object", "ResetConfig", Why::Stub("nothing: the config keeps its values")),
    (ACTOR, "AddSpawnProperty", Why::Stub(NOTHING)),
    (ACTOR, "GetCacheEntry", Why::Stub(NO_CACHE)),
    (ACTOR, "MoveCacheEntry", Why::Stub(NO_CACHE)),
    (KVEHICLE, "GraphData", Why::Stub(NOTHING)),
    (CANVAS, DRAW_3D_LINE, Why::Stub(COUNTED_MISSING)),
    (CANVAS, "DrawPortal", Why::Stub(COUNTED_MISSING)),
    (HUD, DRAW_3D_LINE, Why::Stub(COUNTED_MISSING)),
    (CANVAS, WORLD_TO_SCREEN, Why::Missing(TO_SCREEN)),
    (INTERACTION, WORLD_TO_SCREEN, Why::Missing(TO_SCREEN)),
    ("ZoneInfo", "ZoneActors", Why::Missing("iterates the actors in the zone")),
    (SCRIPTED_TEXTURE, "DrawText", Why::Missing(TEXTURE_CANVAS)),
    (SCRIPTED_TEXTURE, "DrawTile", Why::Missing(TEXTURE_CANVAS)),
    (SCRIPTED_TEXTURE, "TextSize", Why::Missing(TEXTURE_CANVAS)),
    (SCRIPTED_TEXTURE, "DrawColoredText", Why::Stub(NOTHING)),
    (SCRIPTED_TEXTURE, "ReplaceTexture", Why::Stub(NOTHING)),
    (INTERNET_LINK, "GameSpyGameName", Why::Network),
    (INTERNET_LINK, "GameSpyValidate", Why::Network),
    (INTERNET_LINK, "GetLastError", Why::Network),
    (INTERNET_LINK, "GetLocalIP", Why::Network),
    (INTERNET_LINK, "IpAddrToString", Why::Network),
    (INTERNET_LINK, "IsDataPending", Why::Network),
    (INTERNET_LINK, "ParseURL", Why::Network),
    (INTERNET_LINK, "Resolve", Why::Network),
    (INTERNET_LINK, "StringToIpAddr", Why::Network),
    (TCP_LINK, BIND_PORT, Why::Network),
    (TCP_LINK, "Close", Why::Network),
    (TCP_LINK, "IsConnected", Why::Network),
    (TCP_LINK, "Listen", Why::Network),
    (TCP_LINK, "Open", Why::Network),
    (TCP_LINK, READ_BINARY, Why::Network),
    (TCP_LINK, READ_TEXT, Why::Network),
    (TCP_LINK, SEND_BINARY, Why::Network),
    (TCP_LINK, SEND_TEXT, Why::Network),
    (UDP_LINK, BIND_PORT, Why::Network),
    (UDP_LINK, READ_BINARY, Why::Network),
    (UDP_LINK, READ_TEXT, Why::Network),
    (UDP_LINK, SEND_BINARY, Why::Network),
    (UDP_LINK, SEND_TEXT, Why::Network),
    (WEB_REQUEST, "AddVariable", Why::Network),
    (WEB_REQUEST, "DecodeBase64", Why::Network),
    (WEB_REQUEST, "GetVariable", Why::Network),
    (WEB_REQUEST, "GetVariableCount", Why::Network),
    (WEB_REQUEST, "GetVariableNumber", Why::Network),
    (WEB_RESPONSE, "ClearSubst", Why::Network),
    (WEB_RESPONSE, "GetHTTPExpiration", Why::Network),
    (WEB_RESPONSE, "IncludeBinaryFile", Why::Network),
    (WEB_RESPONSE, "IncludeUHTM", Why::Network),
    (WEB_RESPONSE, "LoadParsedUHTM", Why::Network),
    (WEB_RESPONSE, "Subst", Why::Network),
];

/// Events the VM sends by their script name rather than through its event list.
pub const EVENTS_SENT_BY_NAME: &[&str] = &[
    "AddInteraction",
    "Desireability",
    "Login",
    "NotReachableBy",
    "PlayerCalcView",
    "PostLogin",
    "Process_KeyEvent",
    "Process_KeyType",
    "Process_PostRender",
    "Process_PreRender",
    "Process_Tick",
];

/// Keyed by (declaring class, event name).
pub const EVENTS_NOT_SENT: &[(&str, &str, Why)] = &[
    ("Fluid", RENDER_OVERLAYS, Why::Script),
    ("Commandlet", "Main", Why::Editor),
    (ACTOR, "BeginEvent", Why::Script),
    (ACTOR, "BroadcastLocalizedMessage", Why::Script),
    (ACTOR, "DemoPlaySound", Why::Network),
    (ACTOR, "EndEvent", Why::Script),
    (ACTOR, "FinishedInterpolation", Why::Missing("sent when an actor reaches the end of its matinee path")),
    (ACTOR, "KilledBy", Why::Script),
    (ACTOR, "PostEditChange", Why::Editor),
    (ACTOR, "PostTeleport", Why::Script),
    (ACTOR, POST_TOUCH, Why::Missing(AFTER_TOUCH)),
    (ACTOR, "PreLoadGame", Why::Missing("sent before a saved game loads")),
    (ACTOR, "PreTeleport", Why::Script),
    (ACTOR, "TornOff", Why::Network),
    (ACTOR, "Trigger", Why::Script),
    (ACTOR, "UnTrigger", Why::Script),
    (ACTOR, "UsedBy", Why::Script),
    ("Console", "Message", Why::Script),
    (CONTROLLER, "AIHearSound", Why::Missing("tells an AI controller it heard a sound")),
    (CONTROLLER, RENDER_OVERLAYS, Why::Script),
    (GAME_INFO, "Broadcast", Why::Script),
    (GAME_INFO, "BroadcastLocalized", Why::Script),
    (GAME_INFO, "DetailChange", Why::Missing("sent when the detail level changes")),
    (GAME_INFO, "GameEnding", Why::Missing("sent before the level is left")),
    (GAME_INFO, "GetBeaconText", Why::Network),
    (GAME_INFO, "PreLogin", Why::Network),
    (HUD, "ShowUpgradeMenu", Why::Script),
    (HUD, "WorldSpaceOverlays", Why::Missing("draws the HUD's world-space overlays after the scene")),
    (INTERACTION, "ConnectFailure", Why::Network),
    (INTERACTION_MASTER, "Process_Message", Why::Script),
    (INTERACTION_MASTER, "RemoveInteraction", Why::Script),
    (INTERACTION_MASTER, "SetFocusTo", Why::Script),
    ("Inventory", RENDER_OVERLAYS, Why::Script),
    ("JumpPad", POST_TOUCH, Why::Missing(AFTER_TOUCH)),
    (KVEHICLE, "KDriverEnter", Why::Script),
    (KVEHICLE, "KDriverLeave", Why::Script),
    (KVEHICLE, "KVehicleUpdateParams", Why::Script),
    (LEVEL_INFO, "ServerTravel", Why::Script),
    (LEVEL_INFO, "SteamStatsReady", Why::Missing("sent when Steam's stats arrive")),
    ("NavigationPoint", "Accept", Why::Script),
    (PAWN, CLIENT_MESSAGE, Why::Script),
    (PAWN, "SetAnimAction", Why::Script),
    (PAWN, "StopPlayFiring", Why::Script),
    (PLAYER_CONTROLLER, "ClientHearSound", Why::Network),
    (PLAYER_CONTROLLER, CLIENT_MESSAGE, Why::Script),
    (PLAYER_CONTROLLER, "ClientTravel", Why::Network),
    (PLAYER_CONTROLLER, "ClientTravelFailed", Why::Network),
    (PLAYER_CONTROLLER, "ProgressCommand", Why::Network),
    (PLAYER_CONTROLLER, "ReceiveLocalizedMessage", Why::Script),
    (PLAYER_CONTROLLER, "SetProgressMessage", Why::Network),
    (PLAYER_CONTROLLER, "SetProgressTime", Why::Network),
    (PLAYER_CONTROLLER, "TeamMessage", Why::Script),
    (PLAYER_INPUT, PLAYER_INPUT, Why::Script),
    (STATIONARY_WEAPONS, "Activated", Why::Script),
    (STATIONARY_WEAPONS, "Deactivated", Why::Script),
    (WARP_ZONE_INFO, "ForceGenerate", Why::Missing(WARP_LINK)),
    (WARP_ZONE_INFO, "Generate", Why::Missing(WARP_LINK)),
    ("Weapon", RENDER_OVERLAYS, Why::Script),
    ("WeaponAttachment", "ThirdPersonEffects", Why::Script),
    ("FPSController", "ReviveFromStasis", Why::Missing("wakes a controller out of stasis")),
    ("FPSGameInfo", RENDER_OVERLAYS, Why::Script),
    (FPS_PAWN, "IsRunning", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "IsStanding", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "IsWalking", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "PhysPlayRunning", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "PhysPlayStanding", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "PhysPlayWalking", Why::Missing(PAWN_ANIMATION)),
    (FPS_PAWN, "RotateTowards", Why::Missing("turns the pawn toward its focus")),
    (INTERNET_LINK, "ResolveFailed", Why::Network),
    (INTERNET_LINK, "Resolved", Why::Network),
    (TCP_LINK, "Accepted", Why::Network),
    (TCP_LINK, "Closed", Why::Network),
    (TCP_LINK, "Opened", Why::Network),
    (TCP_LINK, RECEIVED_BINARY, Why::Network),
    (TCP_LINK, RECEIVED_LINE, Why::Network),
    (TCP_LINK, RECEIVED_TEXT, Why::Network),
    (UDP_LINK, RECEIVED_BINARY, Why::Network),
    (UDP_LINK, RECEIVED_LINE, Why::Network),
    (UDP_LINK, RECEIVED_TEXT, Why::Network),
    (WEB_RESPONSE, SEND_BINARY, Why::Network),
    (WEB_RESPONSE, SEND_TEXT, Why::Network),
];

#[cfg(test)]
mod tests {
    use p2_script::flags::{FUNC_EVENT, FUNC_NATIVE, FUNC_OPERATOR, FUNC_PRE_OPERATOR};

    use super::{EVENTS_NOT_SENT, EVENTS_SENT_BY_NAME, NOT_ROUTED, Why};
    use crate::native::{FUNCTIONS, NativeFunction};
    use crate::native_id::Native;
    use crate::states::EVENT_NAMES;

    fn listed(rows: &[(&str, &str, Why)], function: &NativeFunction) -> bool {
        rows.iter().any(|&(class, name, _)| class.eq_ignore_ascii_case(function.class) && name.eq_ignore_ascii_case(function.name))
    }

    fn declared(class: &str, name: &str, event: bool) -> bool {
        FUNCTIONS.iter().any(|f| f.class.eq_ignore_ascii_case(class) && f.name.eq_ignore_ascii_case(name) && (f.flags & FUNC_EVENT != 0) == event)
    }

    #[test]
    fn every_retail_native_routes_or_says_why() {
        assert!(!FUNCTIONS.is_empty(), "native/functions.rs is empty: regenerate it with p2-dump --gen-native-functions");
        let unrouted: Vec<_> = FUNCTIONS
            .iter()
            .filter(|f| (f.index != 0 || f.flags & FUNC_NATIVE != 0) && f.flags & (FUNC_OPERATOR | FUNC_PRE_OPERATOR | FUNC_EVENT) == 0)
            .filter(|f| Native::of(f.class, f.name).is_none() && !listed(NOT_ROUTED, f))
            .map(|f| format!("{}.{}", f.class, f.name))
            .collect();
        assert!(unrouted.is_empty(), "retail natives with no route and no reason: {unrouted:?}");
        for &(class, name, why) in NOT_ROUTED {
            assert!(declared(class, name, false), "{class}.{name} is not a retail native");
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
        for &(class, name, _) in EVENTS_NOT_SENT {
            assert!(declared(class, name, true), "{class}.{name} is not a retail event");
        }
    }
}
