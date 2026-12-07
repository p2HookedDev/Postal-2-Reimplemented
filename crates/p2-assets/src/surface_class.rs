#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SurfaceClass {
    #[default]
    Default = 0,
    Metal = 1,
    TileOrGlass = 2,
    Wood = 3,
    Cloth = 4,
    Skin = 5,
    ConcreteOrPlaster = 6,
    Foliage = 7,
}

const NAME_PARTS: [(SurfaceClass, &[&str]); 7] = [
    (SurfaceClass::Cloth, &["cloth", "carpet", "fabric", "curtain", "rug", "towel", "mattress", "sofa", "couch"]),
    (SurfaceClass::Foliage, &["foliage", "leaf", "leaves", "trees", "grass", "plant", "bush", "hedge", "flower", "ivy"]),
    (SurfaceClass::Skin, &["skin", "flesh"]),
    (SurfaceClass::TileOrGlass, &["glass", "window", "tile", "mirror", "porcelain", "ceramic", "marble", "chrome"]),
    (SurfaceClass::Wood, &["wood", "plank", "crate", "board", "timber", "bark"]),
    (SurfaceClass::Metal, &["metal", "steel", "rail", "pipe", "alum", "grate"]),
    (SurfaceClass::ConcreteOrPlaster, &["concrete", "plaster", "brick", "stone", "rock", "cement", "stucco", "asphalt", "road", "sidewalk", "wall"]),
];

impl SurfaceClass {
    pub const ALL: [Self; 8] =
        [Self::Default, Self::Metal, Self::TileOrGlass, Self::Wood, Self::Cloth, Self::Skin, Self::ConcreteOrPlaster, Self::Foliage];

    pub fn of(names: &[&str]) -> Self {
        names.iter().skip(1).chain(names.first()).find_map(|name| named_class(name)).unwrap_or_default()
    }

    pub fn roughness_and_reflectance(self) -> (f32, f32) {
        match self {
            Self::Default => (0.7, 0.04),
            Self::Metal => (0.35, 1.0),
            Self::TileOrGlass => (0.15, 0.05),
            Self::Wood => (0.6, 0.04),
            Self::Cloth => (0.95, 0.03),
            Self::Skin => (0.55, 0.028),
            Self::ConcreteOrPlaster => (0.9, 0.04),
            Self::Foliage => (0.75, 0.035),
        }
    }

    pub fn from_index(index: f32) -> Self {
        Self::ALL.get(index.round().max(0.0) as usize).copied().unwrap_or_default()
    }
}

fn named_class(name: &str) -> Option<SurfaceClass> {
    let mut spaced = String::with_capacity(name.len() * 2);
    let mut after_lower = false;
    for c in name.chars() {
        if after_lower && c.is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(if c.is_ascii_alphabetic() { c.to_ascii_lowercase() } else { ' ' });
        after_lower = c.is_ascii_lowercase();
    }
    let is_word = |part: &str| spaced.split_whitespace().any(|word| word == part || word.strip_suffix('s') == Some(part));
    NAME_PARTS.iter().find(|(_, parts)| parts.iter().any(|&part| is_word(part))).map(|&(class, _)| class)
}

#[cfg(test)]
mod tests {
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
}
