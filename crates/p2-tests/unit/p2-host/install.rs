use super::*;

fn fake_install(name: &str, files: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2-install-test-{}-{name}", std::process::id()));
    for file in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::create_dir_all(dir.join("Maps")).unwrap();
    dir
}

const VALID: [&str; 3] = [r"System\Core.u", r"System\Engine.u", r"System\Default.ini"];

#[test]
fn a_mod_finds_core_and_engine_through_its_ini_paths() {
    let dir = fake_install("game-paths", &[r"Scripts\Core.u", r"Scripts\Engine.u", r"System\Postal2.exe"]);
    fs::create_dir_all(dir.join("System")).unwrap();
    fs::write(dir.join(r"System\Postal2.ini"), "[Core.System]\nPaths=..\\Scripts\\*.u\n").unwrap();
    assert!(validate(&dir).is_ok_and(|info| info.dir == dir));
    fs::write(dir.join(r"System\Postal2.ini"), "[Core.System]\nPaths=..\\System\\*.u\n").unwrap();
    assert!(matches!(validate(&dir), Err(InstallError::NotAnInstall { missing: "Core.u" })));
}

#[test]
fn an_install_whose_system_ini_is_named_after_its_exe() {
    let dir = fake_install("exe-ini", &[r"Scripts\Core.u", r"Scripts\Engine.u", r"System\ParadiseLost.exe"]);
    assert!(matches!(validate(&dir), Err(InstallError::NotAnInstall { missing: DEFAULT_INI })));
    fs::write(dir.join(r"System\Default.ini"), "[Core.System]\nPaths=..\\System\\*.u\n").unwrap();
    assert!(matches!(validate(&dir), Err(InstallError::NotAnInstall { missing: "Core.u" })));
    fs::write(dir.join(r"System\ParadiseLost.ini"), "[Core.System]\nPaths=..\\Scripts\\*.u\n").unwrap();
    assert!(validate(&dir).is_ok_and(|info| info.dir == dir));
}

#[test]
fn valid_install() {
    let dir = fake_install("valid", &VALID);
    let info = validate(&dir).unwrap();
    assert_eq!(info, InstallInfo { dir, installed_type: None, installed_version: None, paradise_lost: false });
}

#[test]
fn missing_engine_is_not_an_install() {
    let dir = fake_install("no-engine", &[r"System\Core.u", r"System\Default.ini"]);
    let error = validate(&dir).unwrap_err();
    assert!(matches!(error, InstallError::NotAnInstall { missing: "Engine.u" }));
    assert!(error.to_string().starts_with("This folder is not a POSTAL 2 install"));
}

#[test]
fn subfolder_resolves_to_parent() {
    let dir = fake_install("subfolder", &VALID);
    assert_eq!(validate(&dir.join("System")).unwrap().dir, dir);
    assert_eq!(validate(&dir.join("Maps")).unwrap().dir, dir);
}

#[test]
fn edition_facts() {
    let dir = fake_install("edition", &[r"System\Core.u", r"System\Engine.u", r"System\Default.ini", r"System\xPatch.ini"]);
    fs::write(dir.join(r"System\Version.ini"), "[Version]\r\nInstalledType=Steam\r\ninstalledversion = 5100\r\n").unwrap();
    fs::create_dir_all(dir.join(r"Paradise Lost\System")).unwrap();
    let info = validate(&dir).unwrap();
    assert_eq!((info.installed_type.as_deref(), info.installed_version.as_deref()), (Some("Steam"), Some("5100")));
    assert!(info.paradise_lost);
    assert_eq!(info.edition(), "POSTAL 2, Steam, version 5100, Paradise Lost found");
}

#[test]
fn edition_line_without_version_ini() {
    let info = InstallInfo { dir: PathBuf::new(), installed_type: None, installed_version: None, paradise_lost: false };
    assert_eq!(info.edition(), "POSTAL 2");
}

#[test]
fn steam_folders_per_library() {
    let folders: Vec<_> = steam_folders([PathBuf::from("A"), PathBuf::from("B")]).collect();
    let expected = |library: &str, name: &str| Path::new(library).join("steamapps").join("common").join(name);
    assert_eq!(
        folders,
        [expected("A", "POSTAL2Complete"), expected("A", "POSTAL 2"), expected("B", "POSTAL2Complete"), expected("B", "POSTAL 2")]
    );
}
