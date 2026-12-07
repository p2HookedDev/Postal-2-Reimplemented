pub const PROJECTOR: u32 = 1 << 31;
pub const TAGGED: u32 = 1 << 30;
pub const ALPHA_TEST: u32 = 1 << 21;
pub const ALPHA_REF_SHIFT: u32 = 22;
pub const TARGETS_SHIFT: u32 = 16;
pub const TARGET_ACTOR: u32 = 1 << 19;
pub const MATERIAL_BLENDING_SHIFT: u32 = 8;
/// Inside the blending byte: safe while every blending value stays below 128.
pub const ON_MOVER: u32 = 1 << 7;
pub const WOUND: u32 = 1 << 15;
/// Blood drying in bits 3..7; the blending keeps bits 0..3.
pub const DRY_SHIFT: u32 = 3;
pub const FADE_SHIFT: u32 = 10;

pub const NO_PROJECTORS: u32 = 1;
pub const ATTACHED: u32 = 2;
pub const STATIC_MESH: u32 = 4;
pub const MOVER: u32 = 8;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_shader_reads_every_tag_bit_as_it_is_written() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/projector.wesl"));
        let named = [
            ("PROJECTOR", PROJECTOR),
            ("TAGGED", TAGGED),
            ("ALPHA_TEST", ALPHA_TEST),
            ("TARGET_ACTOR", TARGET_ACTOR),
            ("ON_MOVER", ON_MOVER),
            ("WOUND", WOUND),
            ("DRY_SHIFT", DRY_SHIFT),
            ("FADE_SHIFT", FADE_SHIFT),
            ("NO_PROJECTORS", NO_PROJECTORS),
            ("ATTACHED", ATTACHED),
            ("STATIC_MESH", STATIC_MESH),
            ("MOVER", MOVER),
        ];
        for (name, bits) in named {
            assert_eq!(shader_const(shader, name) as u32, bits, "{name}");
        }
        assert_eq!(shader_const(shader, "TARGETS") as u32, 0xf << TARGETS_SHIFT);
    }
}
