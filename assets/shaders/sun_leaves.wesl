// Matches `lamps/sun_leaves.rs`; a child with LEAF set is a leaf, sunlit where SUNLIT is set.
struct SunNode {
    plane: vec4<f32>,
    next: vec4<u32>,
}

@group(0) @binding(6) var<storage> sun_nodes: array<SunNode>;

const LEAF: u32 = 0x80000000u;
const SUNLIT: u32 = 1u;
const LEAF_LIFT: f32 = 2.0;

fn leaf_sunlit(position: vec3<f32>, normal: vec3<f32>) -> bool {
    let point = position + normal * LEAF_LIFT;
    var index = 0u;
    for (var step = 0u; step < arrayLength(&sun_nodes); step++) {
        let node = sun_nodes[index];
        let next = node.next[select(1u, 0u, dot(node.plane.xyz, point) >= node.plane.w)];
        if (next & LEAF) != 0u {
            return (next & SUNLIT) != 0u;
        }
        if next >= arrayLength(&sun_nodes) {
            return true;
        }
        index = next;
    }
    return true;
}
