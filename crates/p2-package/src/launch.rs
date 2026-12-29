use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

const INI: &str = "INI=";
const USER_INI: &str = "USERINI=";
const SAVED_GAME_INI: &str = "SAVEDGAMEINI=";
const WIPE_CONFIG: &str = "wipecfg";
const WIDTH: &str = "WIDTH=";
const HEIGHT: &str = "HEIGHT=";
const SIZE_WORDS: [(&str, &str, &str); 8] = [
    ("320x240", "320", "240"),
    ("512x384", "512", "384"),
    ("640x480", "640", "480"),
    ("800x600", "800", "600"),
    ("1024x768", "1024", "768"),
    ("1280x960", "1280", "960"),
    ("1280x1024", "1280", "1024"),
    ("1600x1200", "1600", "1200"),
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    pub ini: Option<String>,
    pub user_ini: Option<String>,
    pub saved_game_ini: Option<String>,
    pub wipe_config: bool,
    pub fullscreen_size: Option<[String; 2]>,
}

impl LaunchOptions {
    pub fn parse(line: &str) -> Self {
        let word = SIZE_WORDS.iter().rev().find(|(word, ..)| parse_param(line, word)).map(|(_, width, height)| [(*width).to_owned(), (*height).to_owned()]);
        let given = parse_value(line, WIDTH).zip(parse_value(line, HEIGHT)).map(|(width, height)| [width, height]);
        Self {
            ini: parse_value(line, INI),
            user_ini: parse_value(line, USER_INI),
            saved_game_ini: parse_value(line, SAVED_GAME_INI),
            wipe_config: parse_param(line, WIPE_CONFIG),
            fullscreen_size: word.or(given),
        }
    }
}

static LAUNCH: OnceLock<LaunchOptions> = OnceLock::new();
static LAUNCHED_SYSTEM: OnceLock<PathBuf> = OnceLock::new();
static RELAUNCHES: AtomicU32 = AtomicU32::new(0);
static NO_OPTIONS: LaunchOptions = LaunchOptions { ini: None, user_ini: None, saved_game_ini: None, wipe_config: false, fullscreen_size: None };

/// Retail's command line belongs to the one game its exe starts, here the first System folder a run starts; other
/// games and relaunches get none.
pub fn launch_options_for(system: &Path) -> &'static LaunchOptions {
    if RELAUNCHES.load(Ordering::Relaxed) > 0 || LAUNCHED_SYSTEM.get_or_init(|| system.to_path_buf()) != system {
        return &NO_OPTIONS;
    }
    LAUNCH.get_or_init(|| LaunchOptions::parse(&std::env::args().skip(1).collect::<Vec<_>>().join(" ")))
}

pub fn relaunch() {
    RELAUNCHES.fetch_add(1, Ordering::Relaxed);
}

pub fn relaunches() -> u32 {
    RELAUNCHES.load(Ordering::Relaxed)
}

fn positions(line: &str, word: &str) -> Vec<usize> {
    line.to_ascii_lowercase().match_indices(&word.to_ascii_lowercase()).map(|(at, _)| at).collect()
}

/// Unlike retail, `INI=` inside `USERINI=` is not a match.
fn parse_value(line: &str, key: &str) -> Option<String> {
    let at = positions(line, key).into_iter().find(|&at| !line[..at].ends_with(|c: char| c.is_ascii_alphanumeric()))?;
    let rest = &line[at + key.len()..];
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or_default(),
        None => rest.split(char::is_whitespace).next().unwrap_or_default(),
    };
    Some(value.to_owned()).filter(|value| !value.is_empty())
}

fn parse_param(line: &str, param: &str) -> bool {
    positions(line, param).into_iter().any(|at| line[..at].ends_with(['-', '/']) && line[at + param.len()..].chars().next().is_none_or(char::is_whitespace))
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-package/launch.rs"]
mod tests;
