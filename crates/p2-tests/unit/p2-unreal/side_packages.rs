use std::path::PathBuf;

use super::*;

#[test]
fn mapped_packages_match_the_whole_file() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut checked = 0;
    for folder in ["Sounds", "Textures", "StaticMeshes", "Animations"] {
        let Ok(entries) = std::fs::read_dir(dir.join(folder)) else { continue };
        let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        files.sort();
        for file in files.iter().step_by(files.len().div_ceil(4).max(1)) {
            let side = SidePackage::open(file).unwrap_or_else(|| panic!("{} does not open", file.display()));
            let data = std::fs::read(file).unwrap();
            let whole = Package::parse(&data).unwrap();
            let names = |p: &Package| p.names.iter().map(|n| n.text.clone()).collect::<Vec<_>>();
            assert_eq!(names(&side.package), names(&whole), "{}", file.display());
            assert_eq!(side.package.exports.len(), whole.exports.len());
            for export in [0, whole.exports.len() / 2, whole.exports.len().saturating_sub(1)] {
                let Some(entry) = whole.exports.get(export) else { continue };
                if whole.object_name(entry.class_index).is_some_and(|c| c.eq_ignore_ascii_case("Sound")) {
                    let duration = p2_assets::read_sound_duration(&whole, &data, entry).ok().flatten();
                    let mapped = p2_assets::read_sound_duration(&side.package, &side.data, &side.package.exports[export]).ok().flatten();
                    assert_eq!(mapped, duration, "{} export {export}", file.display());
                }
            }
            checked += 1;
        }
    }
    assert!(checked >= 8, "{checked} packages");
}
