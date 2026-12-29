use super::*;
use bevy::asset::uuid::Uuid;

#[test]
fn quads_group_by_texture_and_each_run_ends_where_the_next_starts() {
    let [first, second] = [1, 2].map(|n| AssetId::<Image>::Uuid { uuid: Uuid::from_u128(n) });
    let place = GlobalTransform::from_translation(Vec3::new(1.0, 2.0, 3.0));
    let quad = |red| CoronaQuad::new(&place, [red, 0.0, 0.0]);
    let drawn = corona_quads(vec![(second, quad(0.1)), (first, quad(0.2)), (second, quad(0.3))]).expect("three coronas");
    assert_eq!(drawn.runs, [(first, 1), (second, 3)]);
    assert_eq!(drawn.quads[0].color.x, 0.2);
    assert_eq!(drawn.quads[0].right, Vec4::new(0.5, 0.0, 0.0, 0.0));
    assert!(corona_quads(Vec::new()).is_none());
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(CoronaQuad as "Quad" in FILE, { center, right, up, color });
}
