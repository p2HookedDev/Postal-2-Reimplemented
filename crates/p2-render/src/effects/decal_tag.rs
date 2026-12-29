pub const PROJECTOR: u32 = 1 << 31;
pub const TAGGED: u32 = 1 << 30;
pub const ALPHA_TEST: u32 = 1 << 21;
pub const ALPHA_REF_SHIFT: u32 = 22;
pub const TARGETS_SHIFT: u32 = 16;
pub(crate) const TARGET_ACTOR: u32 = 1 << 19;
pub const MATERIAL_BLENDING_SHIFT: u32 = 8;
/// Inside the blending byte: safe while every blending value stays below 128.
pub const ON_MOVER: u32 = 1 << 7;
pub(crate) const WOUND: u32 = 1 << 15;
/// Blood drying in bits 3..7; the blending keeps bits 0..3.
pub(crate) const DRY_SHIFT: u32 = 3;
pub(crate) const FADE_SHIFT: u32 = 10;

pub const NO_PROJECTORS: u32 = 1;
pub const ATTACHED: u32 = 2;
pub const STATIC_MESH: u32 = 4;
pub const MOVER: u32 = 8;

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/decal_tag.rs"]
mod tests;
