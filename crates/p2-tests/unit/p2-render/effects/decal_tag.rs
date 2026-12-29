use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_shader_reads_every_tag_bit_as_it_is_written() {
    let shader = crate::gpu::shaders::DECAL_SHADERS;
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
