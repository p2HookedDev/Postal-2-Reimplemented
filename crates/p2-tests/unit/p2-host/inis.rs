use super::*;

struct Game {
    system: PathBuf,
    copies: PathBuf,
    shared: PathBuf,
}

impl Game {
    fn new(name: &str, system_ini: &str) -> Self {
        let root = std::env::temp_dir().join(format!("p2-host-inis-{name}-{}", std::process::id()));
        let (system, copies, shared) = (root.join("System"), root.join("Copies"), root.join("Shared"));
        for dir in [&system, &copies, &shared] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), system_ini).unwrap();
        std::fs::write(system.join("User.ini"), "[DefaultPlayer]
Name=Played
").unwrap();
        std::fs::write(system.join(DEFAULT_INI), "[FirstRun]
FirstRun=0
[ConfigVer]
ConfigVer=5100
[URL]
LocalMap=Default.fuk
").unwrap();
        std::fs::write(system.join(DEF_USER_INI), "[DefaultPlayer]
Name=Default
").unwrap();
        Self { system, copies, shared }
    }

    fn inis(&self, launch: &LaunchOptions) -> GameInis {
        GameInis { shared: Some(self.shared.clone()), ..GameInis::new(&self.system, Some(self.copies.clone()), launch) }
    }

    fn install(&self) -> Vec<Vec<u8>> {
        ["Postal2.ini", "User.ini", DEFAULT_INI, DEF_USER_INI].iter().map(|name| std::fs::read(self.system.join(name)).unwrap()).collect()
    }

    fn copy(&self, name: &str) -> PathBuf {
        self.copies.join("System").join(name)
    }
}

const SHIPPED: &str = "[FirstRun]
FirstRun=5100
[ConfigVer]
ConfigVer=5100
[URL]
LocalMap=Played.fuk
[Engine.Engine]
ViewportManager=WinDrv.WindowsClient
";

#[test]
fn shipped_inis_at_5100_start_without_any_write() {
    let game = Game::new("shipped", SHIPPED);
    assert_eq!(game.inis(&LaunchOptions::default()).start(&LaunchOptions::default()), Start::Kept);
    assert!(!game.copies.join("System").exists());
    assert_eq!(game.inis(&LaunchOptions::default()).read("Postal2.ini").get("URL", "LocalMap"), Some("Played.fuk"));
}

#[test]
fn an_old_config_version_resets_our_copies_from_the_default_files() {
    let game = Game::new("configver", "[ConfigVer]
ConfigVer=5099
[URL]
LocalMap=Played.fuk
");
    let install = game.install();
    std::fs::create_dir_all(game.copy("")).unwrap();
    std::fs::write(game.copy("User.ini"), "[DefaultPlayer]
Name=Copy
").unwrap();
    std::fs::write(game.copy("User.ini.old"), "older").unwrap();
    std::fs::write(game.copies.join(SETTINGS_FILE), "[URL]
LocalMap=Legacy.fuk
").unwrap();
    let inis = game.inis(&LaunchOptions::default());
    assert_eq!(inis.start(&LaunchOptions::default()), Start::Reset);
    let system = inis.read("Postal2.ini");
    assert_eq!((system.get("URL", "LocalMap"), system.get(FIRST_RUN, FIRST_RUN), system.get(CONFIG_VER, CONFIG_VER)), (Some("Default.fuk"), Some("0"), Some("5100")));
    assert_eq!(inis.read("User.ini").get("DefaultPlayer", "Name"), Some("Default"));
    assert_eq!(std::fs::read_to_string(game.copy("User.ini.old.1")).unwrap(), "[DefaultPlayer]
Name=Copy
");
    assert_eq!(std::fs::read_to_string(game.copy("User.ini.old")).unwrap(), "older");
    assert!(!game.copies.join(SETTINGS_FILE).exists() && game.copies.join("Settings.ini.old").is_file());
    assert_eq!(game.install(), install, "the install's files are never written");
    assert_eq!(inis.start(&LaunchOptions::default()), Start::Kept);
    assert_eq!(inis.read("Postal2.ini").get(FIRST_RUN, FIRST_RUN), Some("5100"));
    assert!(!game.copy("User.ini.old.2").exists(), "a reset copy does not reset again");
}

#[test]
fn a_wipe_resets_the_named_files_and_ends_the_start_before_the_size() {
    let game = Game::new("wipe", SHIPPED);
    std::fs::write(game.system.join("Other.ini"), SHIPPED).unwrap();
    let install = game.install();
    let launch = LaunchOptions::parse("INI=Other.ini USERINI=Mine.ini -wipecfg -800x600");
    let inis = game.inis(&launch);
    assert_eq!(inis.start(&launch), Start::Reset);
    let system = inis.read("Other.ini");
    assert_eq!(system.get("URL", "LocalMap"), Some("Default.fuk"));
    assert_eq!(system.get(WINDOWS_CLIENT, FULLSCREEN_SIZE[0]), None);
    assert_eq!(inis.read("Mine.ini").get("DefaultPlayer", "Name"), Some("Default"));
    assert!(!game.copy("Postal2.ini").exists() && !game.shared.join(SETTINGS_FILE).exists());
    assert_eq!(game.install(), install);
}

#[test]
fn a_size_option_wins_over_the_size_the_games_share() {
    let game = Game::new("size", SHIPPED);
    std::fs::write(game.shared.join(SETTINGS_FILE), "[WinDrv.WindowsClient]
FullscreenViewportX=2560
FullscreenViewportY=1440
").unwrap();
    let install = game.install();
    let launch = LaunchOptions::parse("-800x600");
    let inis = game.inis(&launch);
    assert_eq!(inis.start(&launch), Start::Kept);
    let system = inis.system();
    assert_eq!([system.get(WINDOWS_CLIENT, FULLSCREEN_SIZE[0]), system.get(WINDOWS_CLIENT, FULLSCREEN_SIZE[1])], [Some("800"), Some("600")]);
    assert_eq!(inis.read("Postal2.ini").get(WINDOWS_CLIENT, FULLSCREEN_SIZE[0]), Some("800"));
    assert_eq!(game.install(), install);
}

#[test]
fn a_failed_entry_resets_once_then_fails_and_a_load_clears_it() {
    let game = Game::new("entryfix", SHIPPED);
    let install = game.install();
    let inis = game.inis(&LaunchOptions::default());
    assert_eq!(inis.entry_failed(), EntryFailure::Reset);
    assert_eq!(inis.read("Postal2.ini").get("URL", "LocalMap"), Some("Default.fuk"));
    assert_eq!(inis.entry_failed(), EntryFailure::Failed);
    assert_eq!(inis.entry_failed(), EntryFailure::Reset);
    inis.entry_loaded();
    assert_eq!(inis.read(ENTRY_FIX_INI).get(ENTRY_FIX, ENTRY_FIX), Some("0"));
    assert!(!game.system.join(ENTRY_FIX_INI).exists());
    assert_eq!(game.install(), install);
}

#[test]
fn an_old_one_file_settings_moves_aside_even_when_its_name_is_taken() {
    let game = Game::new("retire", SHIPPED);
    std::fs::write(game.copies.join("Settings.ini.before-per-file"), "first").unwrap();
    std::fs::write(game.copies.join(SETTINGS_FILE), "second").unwrap();
    crate::settings::retire_legacy_settings(&game.copies);
    assert!(!game.copies.join(SETTINGS_FILE).exists());
    assert_eq!(std::fs::read_to_string(game.copies.join("Settings.ini.before-per-file.1")).unwrap(), "second");
}
