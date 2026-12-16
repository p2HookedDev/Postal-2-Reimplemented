import bevy_render::view::View;
import package::p2_render::screen_reads::{SCREEN_AO_ROWS, SCREEN_AO_WRITTEN, SCREEN_HEADER_MARK, SCREEN_SKY_PUBLISHED, SCREEN_SKY_WRITTEN, SCREEN_WRITTEN};

@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var stored: texture_storage_2d<rgba32float, write>;

@compute @workgroup_size(1)
fn mark_header() {
    textureStore(stored, vec2(0u, 0u), vec4(f32(header_bits()), SCREEN_HEADER_MARK, 0.0, 0.0));
}

fn header_bits() -> u32 {
    let flag = textureLoad(screen, vec2(0u, 0u), 0).x;
    let first = textureLoad(screen, vec2(1u, 0u), 0);
    let last = textureLoad(screen, vec2(2u, 0u), 0);
    let ao_flag = textureLoad(screen, vec2(SCREEN_AO_WRITTEN, 0u), 0).x;
    let sky_flag = textureLoad(screen, vec2(SCREEN_SKY_WRITTEN, 0u), 0).x;
    let written = flag == 1.0 && all(first == view.clip_from_world[0]) && all(last == view.clip_from_world[3]);
    if !written {
        return 0u;
    }
    let ao = select(0u, SCREEN_AO_ROWS, ao_flag == 1.0);
    let sky = select(0u, SCREEN_SKY_PUBLISHED, sky_flag == 1.0);
    return SCREEN_WRITTEN | ao | sky;
}
