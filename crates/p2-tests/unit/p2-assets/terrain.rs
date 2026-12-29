use super::*;

fn terrain(z: impl Fn(f32, f32) -> f32) -> Terrain {
    let vertices = (0..9).map(|i| ((i % 3) as f32, (i / 3) as f32)).map(|(x, y)| [x, y, z(x, y)]).collect();
    Terrain {
        width: 3,
        height: 3,
        heightmap: 0,
        scale: Vector::new(1.0, 1.0, 1.0),
        location: Vector::ZERO,
        vertices,
        vertex_colors: Vec::new(),
        quad_visibility: Vec::new(),
        edge_turn: Vec::new(),
        layers: Vec::new(),
        sector_size: 16,
        inverted: false,
        deco_layers: Vec::new(),
    }
}

#[test]
fn oversized_heightmap_is_rejected() {
    let too_big = i32::try_from(MAX_TERRAIN_SIZE + 1).unwrap().to_le_bytes();
    assert!(dimension(&mut Reader::new(&too_big)).is_err());
    assert_eq!(dimension(&mut Reader::new(&64_i32.to_le_bytes())).unwrap(), 64);
}

fn tail_bytes(version: u16) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend([0; 8]);
    bytes.push(0);
    if version < SECTOR_PLANES_BEFORE {
        bytes.push(0);
    }
    bytes.extend([0; 96]);
    if version < OLD_HEIGHTMAP_BEFORE {
        bytes.push(4);
        for height in [1_u16, 2, 3, 4] {
            bytes.extend(height.to_le_bytes());
        }
    }
    bytes.extend(2_i32.to_le_bytes());
    bytes.extend(2_i32.to_le_bytes());
    if LAYER_RECORDS.contains(&version) {
        for _ in 0..LAYER_RECORD_COUNT {
            bytes.extend([0; 28]);
            bytes.push(0);
        }
    }
    if version >= VERTEX_COLORS_FROM {
        bytes.push(1);
        bytes.extend([9, 8, 7, 6]);
    }
    bytes
}

#[test]
fn old_packages_carry_their_heights_inline() {
    let tail = native_tail(&mut Reader::new(&tail_bytes(75)), 75).unwrap();
    assert_eq!((tail.width, tail.height, tail.old_heights), (2, 2, vec![1, 2, 3, 4]));
    assert!(tail.vertex_colors.is_empty());
}

#[test]
fn current_packages_end_with_vertex_colours() {
    let tail = native_tail(&mut Reader::new(&tail_bytes(118)), 118).unwrap();
    assert_eq!((tail.width, tail.height, tail.vertex_colors), (2, 2, vec![[9, 8, 7, 6]]));
    assert!(tail.old_heights.is_empty());
    assert!(native_tail(&mut Reader::new(&tail_bytes(118)), 116).is_err());
}

#[test]
fn flat_terrain_normals_point_up() {
    assert!(terrain(|_, _| 0.0).vertex_normals().iter().all(|&n| n == [0.0, 0.0, 1.0]));
    let inverted = Terrain { inverted: true, ..terrain(|_, _| 0.0) };
    assert!(inverted.vertex_normals().iter().all(|&n| n == [0.0, 0.0, -1.0]));
}

#[test]
fn subdivision_keeps_the_vertices_and_rounds_between_them() {
    let bump = |x: f32, y: f32| if (x, y) == (2.0, 2.0) { 8.0 } else { 0.0 };
    let vertices = (0..25).map(|i| ((i % 5) as f32, (i / 5) as f32)).map(|(x, y)| [x, y, bump(x, y)]).collect();
    let coarse = Terrain { width: 5, height: 5, vertices, ..terrain(|_, _| 0.0) };
    let fine = coarse.subdivided(2);
    assert_eq!((fine.width, fine.height, fine.sector_size), (9, 9, 32));
    for (i, vertex) in coarse.vertices.iter().enumerate() {
        assert_eq!(fine.vertices[(i / 5) * 2 * 9 + (i % 5) * 2], *vertex);
    }
    let flat_middle = 4.0;
    assert!(fine.vertices[4 * 9 + 3][2] > flat_middle, "{:?}", fine.vertices[4 * 9 + 3]);
    assert_eq!(coarse.subdivided(1).vertices, coarse.vertices);
}

#[test]
fn subdivision_leaves_the_quads_around_a_hole_flat() {
    let vertices: Vec<[f32; 3]> = (0..25).map(|i| ((i % 5) as f32, (i / 5) as f32)).map(|(x, y)| [x, y, x * x]).collect();
    let mut quad_visibility = vec![-1_i32];
    quad_visibility[0] &= !(1 << (5 + 1));
    let holed = Terrain { width: 5, height: 5, vertices, quad_visibility, ..terrain(|_, _| 0.0) };
    let fine = holed.subdivided(2);
    assert!(!fine.quad_visible(2, 2) && !fine.quad_visible(3, 3) && fine.quad_visible(4, 2));
    assert_eq!(fine.vertices[2 * 9 + 3][2], 2.5);
    assert_eq!(fine.vertices[4][2], 4.0);
}

#[test]
fn slope_normals_lean_away_from_the_rise() {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    for [x, y, z] in terrain(|x, _| x).vertex_normals() {
        assert!((x + half).abs() < 1e-5 && y.abs() < 1e-5 && (z - half).abs() < 1e-5, "{x} {y} {z}");
    }
}

#[test]
fn decorations_copy_the_corner_alpha_even_under_a_colour_map() {
    use crate::{DecoMaps, TexelMap};
    use p2_script::PropertyValue;

    let field = |name: &str, value| PropertyValue { name: name.into(), array_index: 0, value };
    let radius = Properties { values: vec![field("Max", StoredValue::Float(400.0)), field("Min", StoredValue::Float(100.0))], ..Default::default() };
    let props = Properties { values: vec![field("FadeoutRadius", StoredValue::Struct(radius))], ..Default::default() };
    let mut layer = DecoLayer {
        static_mesh: 1,
        density_map: 2,
        color_map: 3,
        density_multiplier: [1.0; 2],
        scale_multiplier: [[1.0; 2]; 3],
        max_per_quad: 1,
        ..read_deco_layer(&props)
    };
    assert_eq!(layer.fadeout_radius, [100.0, 400.0]);
    assert_eq!(read_deco_layer(&Properties::default()).fadeout_radius, [0.0; 2]);

    let mut ground = terrain(|_, _| 0.0);
    ground.sector_size = 3;
    ground.vertex_colors = (0..9).map(|i| [100, 100, 220, 126 + i]).collect();
    let maps = DecoMaps {
        density: Some(TexelMap { width: 1, height: 1, texels: &[255] }),
        color: Some(TexelMap { width: 1, height: 1, texels: &[[0, 255, 128, 0]] }),
        scale: None,
    };
    let colors = |ground: &Terrain, layer: &DecoLayer| {
        ground.decorations(layer, &ground.vertices, &maps).into_iter().map(|d| d.color).collect::<Vec<_>>()
    };
    assert_eq!(colors(&ground, &layer), [126, 127, 129, 130].map(|a| [50, 100, 0, a]));
    layer.disregard_terrain_lighting = true;
    assert_eq!(colors(&ground, &layer), [[63, 127, 0, 255]; 4]);

    ground.vertex_colors.clear();
    assert_eq!(colors(&ground, &layer), [[63, 127, 0, 255]; 4]);
    layer.disregard_terrain_lighting = false;
    assert_eq!(colors(&ground, &layer), [[128, 255, 0, 255]; 4]);
}
