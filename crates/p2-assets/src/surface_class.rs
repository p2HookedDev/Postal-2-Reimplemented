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
#[path = "../../p2-tests/unit/p2-assets/surface_class.rs"]
mod tests;
