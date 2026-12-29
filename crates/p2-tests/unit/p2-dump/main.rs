use super::*;

#[test]
fn dump_core_u() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR") else {
        eprintln!("P2_GAME_DIR unset, skipping");
        return;
    };
    let data = std::fs::read(Path::new(&dir).join("System/Core.u")).unwrap();
    let pkg = Package::parse(&data).unwrap();
    let mut out = Vec::new();
    dump(&pkg, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("version 118 licensee 2"));
    assert!(!text.contains("<invalid>"));
}
