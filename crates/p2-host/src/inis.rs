use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use p2_bevy_assets::library::{SYSTEM_FOLDER, game_folder_of};
use p2_package::{DEFAULT_INI, Ini, LaunchOptions, atoi, launch_options_for, mirrored_path, relaunch, relaunches, system_ini_file, system_ini_path};

use crate::game_dir::user_data;
use crate::settings::{SETTINGS_FILE, machine_sections, machine_settings, share_machine_keys, write_ini};
use crate::window::ENGINE_SECTION;

const USER_INI: &str = "User.ini";
const DEF_USER_INI: &str = "DefUser.ini";
/// Retail backs the user ini up under this name whatever the user ini is called.
const USER_BACKUP: &str = "User.ini.old";
const BACKUP_SUFFIX: &str = ".old";
const CONFIG_VER: &str = "ConfigVer";
const FIRST_RUN: &str = "FirstRun";
const ENTRY_FIX: &str = "EntryFix";
const ENTRY_FIX_INI: &str = "EntryFix.ini";
/// Retail resets a system ini whose `ConfigVer` is below this, and raises `FirstRun` to it at every start.
const CONFIG_VERSION: i32 = 5100;
const WINDOWS_CLIENT: &str = "WinDrv.WindowsClient";
const FULLSCREEN_SIZE: [&str; 2] = ["FullscreenViewportX", "FullscreenViewportY"];

static STARTED: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Kept,
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryFailure {
    Reset,
    Failed,
}

pub struct GameInis {
    system: PathBuf,
    copies: Option<PathBuf>,
    shared: Option<PathBuf>,
    system_ini: String,
    user_ini: String,
}

impl GameInis {
    pub fn new(system: &Path, copies: Option<PathBuf>, launch: &LaunchOptions) -> Self {
        let system_ini = system_ini_path(system, launch.ini.as_deref()).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let user_ini = launch.user_ini.clone().unwrap_or_else(|| USER_INI.to_owned());
        Self { system: system.to_path_buf(), copies, shared: user_data(), system_ini, user_ini }
    }

    pub fn of(root: &Path, system: &Path) -> Self {
        Self::new(system, user_data().map(|data| game_folder_of(&data, root, system)), launch_options_for(system))
    }

    fn copy(&self, name: &str) -> Option<PathBuf> {
        mirrored_path(&self.system, self.copies.as_deref()?, name)
    }

    fn source(&self, name: &str) -> PathBuf {
        if name.eq_ignore_ascii_case(&self.system_ini) {
            return system_ini_file(&self.system, &self.system.join(name), self.copies.as_deref());
        }
        let install = self.system.join(name);
        match self.copy(name).filter(|copy| copy.is_file()) {
            Some(copy) => copy,
            None if name.eq_ignore_ascii_case(&self.user_ini) && !install.is_file() => self.system.join(DEF_USER_INI),
            None => install,
        }
    }

    pub fn read(&self, name: &str) -> Ini {
        Ini::read(self.source(name)).unwrap_or_default()
    }

    pub fn system(&self) -> Ini {
        let mut ini = self.read(&self.system_ini);
        ini.overlay_keys(&machine_settings(self.shared.clone()), |_, _| true);
        ini
    }

    fn number(&self, name: &str, section: &str, key: &str) -> i32 {
        self.read(name).get(section, key).map_or(0, |value| atoi(value.trim_start()))
    }

    fn set(&self, name: &str, section: &str, key: &str, value: &str) {
        let mut ini = self.read(name);
        if ini.get(section, key) == Some(value) {
            return;
        }
        ini.set(section, key, value);
        if let Some(copy) = self.copy(name) {
            write_ini(&copy, &ini);
        }
    }

    pub fn start(&self, launch: &LaunchOptions) -> Start {
        if (launch.wipe_config || self.number(&self.system_ini, CONFIG_VER, CONFIG_VER) < CONFIG_VERSION) && self.reset() {
            return Start::Reset;
        }
        if let Some(size) = &launch.fullscreen_size {
            let mut written = Ini::default();
            for (key, value) in FULLSCREEN_SIZE.into_iter().zip(size) {
                self.set(&self.system_ini, WINDOWS_CLIENT, key, value);
                written.set(WINDOWS_CLIENT, key, value);
            }
            // The shared device settings lie over the system ini, so an older size kept there would hide this one.
            if let Some(shared) = &self.shared {
                let system = self.system();
                share_machine_keys(shared, &written, &machine_sections(|key| system.get(ENGINE_SECTION, key).map(str::to_owned)));
            }
        }
        let first_run = self.number(&self.system_ini, FIRST_RUN, FIRST_RUN).max(CONFIG_VERSION);
        self.set(&self.system_ini, FIRST_RUN, FIRST_RUN, &first_run.to_string());
        Start::Kept
    }

    /// Unlike retail, which writes the default files over the inis, ours moves our copies aside. The default
    /// `ConfigVer` raised stays below the reset's own, so the reset cannot loop.
    pub fn reset(&self) -> bool {
        let (Some(copies), Ok(mut system)) = (&self.copies, Ini::read(self.system.join(DEFAULT_INI))) else { return false };
        let system_backup = format!("{}{BACKUP_SUFFIX}", self.system_ini);
        for (name, backup) in [(self.system_ini.as_str(), system_backup.as_str()), (self.user_ini.as_str(), USER_BACKUP)] {
            if let Some(copy) = self.copy(name).filter(|copy| copy.is_file()) {
                move_aside(&copy, backup);
            }
        }
        let legacy = copies.join(SETTINGS_FILE);
        if legacy.is_file() {
            move_aside(&legacy, &format!("{SETTINGS_FILE}{BACKUP_SUFFIX}"));
        }
        if system.get(CONFIG_VER, CONFIG_VER).is_none_or(|value| atoi(value.trim_start()) < CONFIG_VERSION) {
            system.set(CONFIG_VER, CONFIG_VER, &CONFIG_VERSION.to_string());
        }
        let user = Ini::read(self.system.join(DEF_USER_INI)).unwrap_or_default();
        for (name, ini) in [(&self.system_ini, system), (&self.user_ini, user)] {
            if let Some(copy) = self.copy(name) {
                write_ini(&copy, &ini);
            }
        }
        true
    }

    /// Retail resets the inis once when the Entry map fails to load, and fails the start when that was already tried.
    pub fn entry_failed(&self) -> EntryFailure {
        if self.number(ENTRY_FIX_INI, ENTRY_FIX, ENTRY_FIX) == 0 {
            self.reset();
            self.set(ENTRY_FIX_INI, ENTRY_FIX, ENTRY_FIX, "1");
            EntryFailure::Reset
        } else {
            self.set(ENTRY_FIX_INI, ENTRY_FIX, ENTRY_FIX, "0");
            EntryFailure::Failed
        }
    }

    pub fn entry_loaded(&self) {
        self.set(ENTRY_FIX_INI, ENTRY_FIX, ENTRY_FIX, "0");
    }
}

/// Unlike retail, which overwrites an old backup, a taken name moves on to `name.1`, `name.2` ... so none is lost.
pub(crate) fn move_aside(file: &Path, name: &str) {
    let Some(dir) = file.parent() else { return };
    let free = (0..).map(|n| dir.join(if n == 0 { name.to_owned() } else { format!("{name}.{n}") })).find(|path| !path.exists());
    if let Some(free) = free
        && let Err(error) = std::fs::rename(file, &free)
    {
        bevy::log::warn!("moving {} aside: {error}", file.display());
    }
}

pub fn start_game(root: &Path, system: &Path) {
    {
        let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
        let at = relaunches();
        if !system.is_dir() || started.iter().any(|(done, when)| done == system && *when == at) {
            return;
        }
        started.push((system.to_path_buf(), at));
    }
    if GameInis::of(root, system).start(launch_options_for(system)) == Start::Reset {
        relaunch();
        start_game(root, system);
    }
}

pub fn system_ini(root: &Path) -> Ini {
    let system = root.join(SYSTEM_FOLDER);
    start_game(root, &system);
    GameInis::of(root, &system).system()
}

#[cfg(test)]
mod tests {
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
}
