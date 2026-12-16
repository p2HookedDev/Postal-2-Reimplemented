import package::p2_render::lamp_pages::{BOUNDS_TEXELS, PAGE_TEXELS, UNDRAWN_BOUNDS};

@group(0) @binding(0) var atlas: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> corners: array<vec2<u32>>;
@group(0) @binding(2) var bounds: texture_storage_2d<r32uint, write>;

const BLOCKS_ACROSS: u32 = u32(PAGE_TEXELS / BOUNDS_TEXELS);

// One group a slot drawn this frame, one invocation a block of it: the least and greatest depth its texels hold. The
// atlas holds halves, so both pack exactly.
@compute @workgroup_size(BLOCKS_ACROSS, BLOCKS_ACROSS, 1)
fn bound(@builtin(workgroup_id) slot: vec3<u32>, @builtin(local_invocation_id) block: vec3<u32>) {
    let side = u32(BOUNDS_TEXELS);
    let first = corners[slot.x] + block.xy * side;
    var depths = vec2(65504.0, -65504.0);
    for (var y = 0u; y < side; y++) {
        for (var x = 0u; x < side; x++) {
            let depth = textureLoad(atlas, first + vec2(x, y), 0).x;
            depths = vec2(min(depths.x, depth), max(depths.y, depth));
        }
    }
    textureStore(bounds, first / side, vec4(pack2x16float(depths) ^ UNDRAWN_BOUNDS, 0u, 0u, 0u));
}
