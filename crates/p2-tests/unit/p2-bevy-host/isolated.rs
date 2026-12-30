pub(crate) const SILENT_WAV: &[u8] = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x22\x56\0\0\x22\x56\0\0\x01\0\x08\0data\x04\0\0\0\x80\x80\x80\x80";

pub(crate) fn empty_save(map: &str) -> p2_unreal::SaveGame {
    let mut save = p2_unreal::SaveGame::decode(b"P2RSAVE\0\x04\0\0\0\x01M\0\0\0\0").unwrap();
    save.map = map.to_owned();
    save
}

pub(crate) fn game_folder(module: &str, test: &str) -> bool {
    const ALONE: &str = "P2_TEST_GAME_FOLDER_ALONE";
    let (_, module) = module.split_once("::").unwrap();
    let name = format!("{module}::{test}");
    if std::env::var(ALONE).is_ok_and(|value| value == name) {
        return true;
    }
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name.as_str(), "--exact"])
        .env(ALONE, &name)
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && output.contains("1 passed"), "{output}{}", String::from_utf8_lossy(&run.stderr));
    false
}
