use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

const USER_DATA: &str = "UserData";
const GAME_DIR_FILE: &str = "game_dir.txt";

static GAME_FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

pub fn is_game_dir(path: &Path) -> bool {
    crate::install::validate(path).is_ok_and(|info| info.dir == path)
}

pub fn user_data() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(USER_DATA))
}

pub fn game_folder_of(user_data: &Path, root: &Path, system: &Path) -> PathBuf {
    let inside = system.parent().and_then(|game| game.strip_prefix(root).ok()).unwrap_or(Path::new(""));
    user_data.join(root.file_name().unwrap_or_default()).join(inside)
}

pub fn enter_game(root: &Path, system: &Path) {
    let folder = user_data().map(|data| game_folder_of(&data, root, system));
    *GAME_FOLDER.write().unwrap_or_else(PoisonError::into_inner) = folder;
}

pub fn game_folder() -> Option<PathBuf> {
    GAME_FOLDER.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn game_dir_file() -> Option<PathBuf> {
    Some(user_data()?.join(GAME_DIR_FILE))
}

pub fn known_game_dir() -> Option<PathBuf> {
    let from_env = std::env::var_os("P2_GAME_DIR").map(PathBuf::from);
    let saved = game_dir_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| PathBuf::from(text.trim()));
    from_env.into_iter().chain(saved).find(|dir| is_game_dir(dir))
}

pub fn save_game_dir(dir: &Path) -> std::io::Result<()> {
    let file = game_dir_file().ok_or_else(|| std::io::Error::other("no user data folder"))?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(file, dir.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_install_and_each_game_inside_one_has_its_own_folder() {
        let data = Path::new("UserData");
        let postal = Path::new("Steam").join("POSTAL2Complete");
        assert_eq!(game_folder_of(data, &postal, &postal.join("System")), data.join("POSTAL2Complete"));
        let paradise = postal.join("Paradise Lost").join("System");
        assert_eq!(game_folder_of(data, &postal, &paradise), data.join("POSTAL2Complete").join("Paradise Lost"));
    }
}
