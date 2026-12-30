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
