pub const SHOW_ACTORS: u32 = 0x8;
pub const SHOW_SKY: u32 = 0x4;
pub const SHOW_TERRAIN: u32 = 0x0002_0000;
pub const SHOW_FOG: u32 = 0x0004_0000;
pub const SHOW_CORONAS: u32 = 0x0020_0000;
pub const SHOW_PARTICLES: u32 = 0x0080_0000;

pub fn show_bit_on(flags: Option<u32>, bit: u32) -> bool {
    flags.is_none_or(|flags| flags & bit != 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderMode {
    Wire,
    Unlit,
    Lit,
    LightingOnly,
    DepthComplexity,
}

impl RenderMode {
    pub fn of(rend_map: i32) -> Self {
        match rend_map {
            1 | 13..=15 => Self::Wire,
            5 | 30 => Self::Lit,
            7 => Self::LightingOnly,
            8 => Self::DepthComplexity,
            _ => Self::Unlit,
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-handoff/show.rs"]
mod tests;
