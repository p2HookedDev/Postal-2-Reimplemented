use super::*;
use bevy::math::Vec3;
use bevy::mesh::VertexAttributeValues;

#[test]
fn terrain_sector_vertices_keep_first_use_order() {
    assert_eq!(terrain_sector_vertices(&[[2, 0, 3], [0, 3, 1]], 4), vec![2, 0, 3, 1]);
}

#[test]
fn terrain_layers_share_their_sector_bounds() {
    let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let triangles = [[0, 2, 3], [0, 3, 1]];
    let positions = |alpha: &[f32]| {
        let mesh = terrain_layer_mesh(&vertices, &[], &SectorVertices::new(&triangles, vertices.len()), &[[0.0; 2]; 4], &[], None, Some(alpha));
        let indices = mesh.indices().map_or(0, |indices| indices.len());
        let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        (positions.clone(), indices)
    };
    let (full, full_indices) = positions(&[1.0; 4]);
    let (corner, corner_indices) = positions(&[0.0, 1.0, 0.0, 0.0]);
    assert_eq!(full, corner);
    assert_eq!((full_indices, corner_indices), (6, 3));
}

#[test]
fn terrain_lighting_is_raw() {
    let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let colors = |lighting: Option<&[[u8; 4]]>| {
        let mesh = terrain_layer_mesh(&vertices, &[], &SectorVertices::new(&[[0, 1, 2]], vertices.len()), &[], &[], lighting, None);
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!() };
        colors.clone()
    };
    let lit = colors(Some(&[[255, 128, 0, 7]; 3][..]));
    assert_eq!(lit[0], [1.0, 128.0 / 255.0, 0.0, 0.0]);
    assert_eq!(colors(None)[0], [0.5, 0.5, 0.5, 0.0]);
}

#[test]
fn alpha_maps_have_mips() {
    let image = alpha_map_image(4, 2, &[0, 255, 255, 255, 0, 255, 255, 255]);
    assert_eq!(image.texture_descriptor.format, GpuFormat::R8Unorm);
    assert_eq!(image.texture_descriptor.mip_level_count, 2);
    assert_eq!(image.data.unwrap()[8..], [128, 255]);
}

#[test]
fn terrain_faces_up() {
    use bevy::mesh::VertexAttributeValues;

    let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let triangles = [[0, 2, 3], [0, 3, 1]];
    let mesh = terrain_layer_mesh(&vertices, &[], &SectorVertices::new(&triangles, vertices.len()), &[[0.0; 2]; 4], &[], None, None);
    let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
        panic!("positions missing");
    };
    let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
    for triangle in indices.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(positions[triangle[k]]));
        assert!((b - a).cross(c - a).y > 0.0, "triangle {triangle:?} faces down");
    }
}
