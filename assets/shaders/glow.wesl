import bevy_pbr::render::mesh_functions::get_tag;

// Matches `lighting/actor_light.rs` `glow_tag`: the glow rides in the mesh tag's top half, zero for none.
const GLOW_TAG_SHIFT: u32 = 16u;
const GLOW_MIDDLE: f32 = 0.1;
const GLOW_SWING: f32 = 0.15;

fn tag_glow(instance_index: u32) -> f32 {
    let held = get_tag(instance_index) >> GLOW_TAG_SHIFT;
    if held == 0u {
        return 0.0;
    }
    return GLOW_MIDDLE + GLOW_SWING * (f32(held) - 32768.0) / 32767.0;
}
