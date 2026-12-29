use p2_package::ini_truthy;

use crate::window::ENGINE_SECTION;

const USE_SOUND: &str = "UseSound";
const NO_SOUND: &str = "nosound";
const GAME_ENGINE: &str = "GameEngine";
const DEFAULT_GAME_ENGINE: &str = "Engine.GameEngine";

pub fn use_sound(lookup: impl Fn(&str, &str) -> Option<String>, args: impl IntoIterator<Item = String>) -> bool {
    let engine = lookup(ENGINE_SECTION, GAME_ENGINE).filter(|class| !class.is_empty()).unwrap_or_else(|| DEFAULT_GAME_ENGINE.to_owned());
    let value = [engine.as_str(), DEFAULT_GAME_ENGINE, ENGINE_SECTION].into_iter().find_map(|section| lookup(section, USE_SOUND));
    let switched_on = value.is_none_or(|value| ini_truthy(&value));
    switched_on && !args.into_iter().any(|arg| arg.strip_prefix(['-', '/']).is_some_and(|word| word.eq_ignore_ascii_case(NO_SOUND)))
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-host/audio.rs"]
mod tests;
