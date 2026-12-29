use super::*;

#[test]
fn ini_options_take_the_text_after_the_key() {
    let options = LaunchOptions::parse("Suburbs-1 ini=Other.ini USERINI=\"My User.ini\" SAVEDGAMEINI=Slots.ini -WipeCfg");
    assert_eq!(options.ini.as_deref(), Some("Other.ini"));
    assert_eq!(options.user_ini.as_deref(), Some("My User.ini"));
    assert_eq!(options.saved_game_ini.as_deref(), Some("Slots.ini"));
    assert!(options.wipe_config);
    let user_only = LaunchOptions::parse("USERINI=Mine.ini");
    assert_eq!((user_only.ini, user_only.user_ini.as_deref()), (None, Some("Mine.ini")));
    assert!(!LaunchOptions::parse("wipecfg -wipecfgs").wipe_config);
    assert_eq!(LaunchOptions::parse(""), LaunchOptions::default());
}

#[test]
fn the_command_line_belongs_to_the_first_game_started() {
    assert!(!std::ptr::eq(launch_options_for(Path::new("Game/System")), &NO_OPTIONS));
    assert!(std::ptr::eq(launch_options_for(Path::new("Game/Other/System")), &NO_OPTIONS));
}

#[test]
fn a_size_word_wins_over_width_and_height() {
    let size = |line: &str| LaunchOptions::parse(line).fullscreen_size;
    assert_eq!(size("WIDTH=1920 HEIGHT=1080"), Some(["1920".to_owned(), "1080".to_owned()]));
    assert_eq!(size("WIDTH=1920"), None);
    assert_eq!(size("WIDTH=1920 HEIGHT=1080 -800x600"), Some(["800".to_owned(), "600".to_owned()]));
    assert_eq!(size("/640x480 -1600x1200"), Some(["1600".to_owned(), "1200".to_owned()]));
    assert_eq!(size("-640x4800"), None);
}
