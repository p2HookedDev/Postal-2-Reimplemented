use p2_package::ini_truthy;

use crate::window::ENGINE_SECTION;

const USE_SOUND: &str = "UseSound";
const NO_SOUND: &str = "nosound";

pub fn use_sound(lookup: impl Fn(&str, &str) -> Option<String>, args: impl IntoIterator<Item = String>) -> bool {
    let switched_on = lookup(ENGINE_SECTION, USE_SOUND).is_none_or(|value| ini_truthy(&value));
    switched_on && !args.into_iter().any(|arg| arg.strip_prefix(['-', '/']).is_some_and(|word| word.eq_ignore_ascii_case(NO_SOUND)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ini(value: Option<&str>) -> impl Fn(&str, &str) -> Option<String> {
        move |section, key| (section == ENGINE_SECTION && key == USE_SOUND).then(|| value.map(str::to_owned)).flatten()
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
