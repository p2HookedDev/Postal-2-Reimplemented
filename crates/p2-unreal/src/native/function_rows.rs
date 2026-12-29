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
#[path = "../../../p2-tests/unit/p2-unreal/native/function_rows.rs"]
mod tests;
