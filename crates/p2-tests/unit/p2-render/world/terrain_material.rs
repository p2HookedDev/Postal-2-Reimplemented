use super::*;

#[test]
fn sectors_past_the_layer_limit_or_with_shader_layers_keep_their_passes() {
    assert!(one_pass(1, false));
    assert!(one_pass(MAX_LAYERS, false));
    assert!(!one_pass(MAX_LAYERS + 1, false));
    assert!(!one_pass(3, true));
    assert!(!one_pass(0, false));
}

#[test]
fn terrain_coverage_takes_the_place_of_the_material_blend() {
    let mut layers = Layers::default();
    layers.pass.blend = Some(p2_assets::FrameBufferBlending::AlphaModulate);
    layers.pass.depth_write = Some(false);
    let key = SkyKey::from(&TerrainLayer::new(Handle::default(), &layers));
    assert_eq!(key.pass.blend, None);
    assert_eq!(key.pass.depth_write, Some(false));
}

#[test]
fn the_uv_rows_give_the_cpu_layer_uv() {
    let matrix = [[0.01, 0.002, 0.0, 0.0], [-0.003, 0.02, 0.0, 0.0], [0.004, -0.005, 0.0, 0.0], [0.25, -0.75, 0.0, 1.0]];
    let center = Vec3::new(1200.0, -300.0, 4500.0);
    let [u, v] = bevy_uv_rows(&matrix, center);
    for [x, y, z] in [[0.0, 0.0, 0.0], [5120.0, -2048.0, 312.0], [-700.5, 64.0, -1300.0]] {
        let cpu = [0, 1].map(|c| x * matrix[0][c] + y * matrix[1][c] + z * matrix[2][c] + matrix[3][c]);
        let p = Vec3::from(p2_bevy_assets::to_bevy([x, y, z])) - center;
        let gpu = [u.truncate().dot(p) + u.w, v.truncate().dot(p) + v.w];
        for c in 0..2 {
            assert!((gpu[c] - cpu[c]).abs() < 1e-3, "{gpu:?} {cpu:?}");
        }
    }
}

#[test]
fn layers_fill_in_order_and_the_first_takes_no_alpha_map() {
    let a: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e01");
    let b: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e02");
    let c: Handle<Image> = bevy::asset::uuid_handle!("0b6f1c2e-5d4a-4e3b-9c8d-1a2b3c4d5e03");
    let layer = |texture: &Handle<Image>, alpha_map: &Handle<Image>| TerrainPassLayer {
        texture: texture.clone(),
        alpha_map: alpha_map.clone(),
        matrix: [[0.0; 4]; 4],
    };
    let layers = [layer(&a, &b), layer(&b, &c), layer(&c, &a)];
    let material = TerrainLayers::new(&layers, Vec3::ZERO);
    assert_eq!(material.params.count.x, 3);
    assert_eq!(material.texture_2, Some(c.clone()));
    assert_eq!(material.texture_3, None);
    assert_eq!(material.alpha_map_1, Some(c));
    let many = vec![layer(&a, &b); MAX_LAYERS + 2];
    assert_eq!(TerrainLayers::new(&many, Vec3::ZERO).params.count.x, MAX_LAYERS as u32);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(TerrainParams as "TerrainParams" in TERRAIN_FILE, { u, v, count, sky_eye, sky_turn });
}
