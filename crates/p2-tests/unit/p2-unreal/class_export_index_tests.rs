use super::class_export_index;

#[test]
fn finds_classes_by_any_case_first_wins() {
    let exports = [(-3, "Shotgun"), (0, "ShotgunWeapon"), (0, "Shotgun"), (0, "SHOTGUN"), (5, "Default__x")];
    let index = class_export_index(exports.into_iter());
    assert_eq!(index.get("shotgun"), Some(&2));
    assert_eq!(index.get("shotgunweapon"), Some(&1));
    assert_eq!(index.get("default__x"), None);
    assert_eq!(index.len(), 2);
}
