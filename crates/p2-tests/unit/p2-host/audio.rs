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
