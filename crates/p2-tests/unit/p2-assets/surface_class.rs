use super::*;

#[test]
fn names_pick_the_class() {
    assert_eq!(SurfaceClass::of(&["Furniture", "RedCarpet", "Carpets"]), SurfaceClass::Cloth);
    assert_eq!(SurfaceClass::of(&["Metals", "Railing01", "Rails"]), SurfaceClass::Metal);
    assert_eq!(SurfaceClass::of(&["Hospital", "WhiteTile", "Floors"]), SurfaceClass::TileOrGlass);
    assert_eq!(SurfaceClass::of(&["Buildings", "PlasterB", "Walls"]), SurfaceClass::ConcreteOrPlaster);
    assert_eq!(SurfaceClass::of(&["Nature", "Oak", "Trees"]), SurfaceClass::Foliage);
    assert_eq!(SurfaceClass::of(&["Houses", "OakPlanks", "Floor"]), SurfaceClass::Wood);
    assert_eq!(SurfaceClass::of(&["Characters", "DudeHead", "Skins"]), SurfaceClass::Skin);
    assert_eq!(SurfaceClass::of(&["Town", "Crosswalk", "Streets"]), SurfaceClass::Default);
    assert_eq!(SurfaceClass::of(&["Woods", "Thing", "Misc"]), SurfaceClass::Wood);
    assert_eq!(SurfaceClass::of(&[]), SurfaceClass::Default);
}

#[test]
fn only_whole_words_count_and_the_own_name_comes_first() {
    for unsure in [["Trailers", "TrailerSide", "Ext"], ["Signs", "Billboard01", "Ads"], ["Props", "Rocket", "Drugs"], ["Misc", "Textile", "Glasses"]] {
        assert_eq!(SurfaceClass::of(&unsure), SurfaceClass::Default, "{unsure:?}");
    }
    assert_eq!(SurfaceClass::of(&["Tiles", "BrickWall", "Walls"]), SurfaceClass::ConcreteOrPlaster);
    assert_eq!(SurfaceClass::of(&["Tiles", "Thing", "Misc"]), SurfaceClass::TileOrGlass);
    assert_eq!(SurfaceClass::of(&["Town", "GuardRail", "Fences"]), SurfaceClass::Metal);
}
