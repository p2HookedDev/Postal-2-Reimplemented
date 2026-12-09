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
mod tests {
    use super::*;

    fn ini(value: Option<&str>) -> impl Fn(&str, &str) -> Option<String> {
        move |section, key| (section == DEFAULT_GAME_ENGINE && key == USE_SOUND).then(|| value.map(str::to_owned)).flatten()
    }

    #[test]
    fn sound_is_read_from_the_named_engine_class_first() {
        let system = p2_package::Ini::parse("[Engine.Engine]
GameEngine=Pkg.MyEngine
UseSound=False
[Engine.GameEngine]
UseSound=True
[Pkg.MyEngine]
UseSound=False
");
        fn lookup(system: &p2_package::Ini) -> impl Fn(&str, &str) -> Option<String> + '_ {
            move |section, key| system.get(section, key).map(str::to_owned)
        }
        assert!(!use_sound(lookup(&system), Vec::new()));
        let shipped = p2_package::Ini::parse("[Engine.Engine]
GameEngine=Engine.GameEngine
UseSound=False
[Engine.GameEngine]
UseSound=True
");
        assert!(use_sound(lookup(&shipped), Vec::new()), "the engine class's own section wins over the base class's");
        let silent = p2_package::Ini::parse("[Engine.GameEngine]
UseSound=False
");
        assert!(!use_sound(lookup(&silent), Vec::new()));
    }

    #[test]
    fn sound_follows_the_ini_and_the_command_line() {
        let args = |list: &[&str]| list.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>();
        assert!(use_sound(ini(None), args(&[])));
        assert!(use_sound(ini(Some("True")), args(&["Suburbs-1"])));
        assert!(!use_sound(ini(Some("False")), args(&[])));
        assert!(!use_sound(ini(Some("True")), args(&["-NOSOUND"])));
        assert!(!use_sound(ini(None), args(&["/nosound"])));
        assert!(use_sound(ini(None), args(&["nosound"])));
    }
}
