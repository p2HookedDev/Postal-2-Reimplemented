// One frame's page table changes: a head whose x counts the (word, value) pairs after it.
@group(0) @binding(0) var<storage, read> changes: array<vec2<u32>>;
@group(0) @binding(1) var<storage, read_write> lists: array<u32>;

const GROUP_SIZE: u32 = 64u;

@compute @workgroup_size(GROUP_SIZE)
fn scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < changes[0].x {
        let change = changes[id.x + 1u];
        lists[change.x] = change.y;
    }
}
