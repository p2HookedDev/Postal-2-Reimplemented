use super::*;
use crate::effects::particle_throw::next_unit;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};

#[test]
fn masked_triangles_are_placed_and_keep_their_uvs() {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    mesh.insert_indices(Indices::U16(vec![0, 2, 1]));
    let triangles = masked_triangles(&mesh, &Transform::from_xyz(10.0, 0.0, 0.0));
    assert_eq!(triangles, vec![[[10.0, 0.0, 0.0, 0.0, 0.0], [10.0, 1.0, 0.0, 0.0, 1.0], [11.0, 0.0, 0.0, 1.0, 0.0]]]);
}

#[test]
fn only_surface_hits_see_meshes_that_block_nothing() {
    let slab = MeshCollision::placed([[[-50.0, -50.0, 5.0], [50.0, -50.0, 5.0], [0.0, 50.0, 5.0]]], Vector::ZERO, p2_math::Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO);
    let level = crate::world::level::static_collision((Model::default(), Default::default()), Vec::new(), Vec::new(), vec![slab], Vec::new(), Vec::new(), Vec::new());
    let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -20.0));
    assert!(level.first_hit(from, to).is_none());
    assert!(level.light_passes(from, to));
    assert!(level.surface_hit(from, to).is_some_and(|hit| (hit.location.z - 5.0).abs() < 1e-3));
}

#[test]
fn a_box_of_level_triangles_picks_those_reaching_into_it() {
    let inside = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
    let crossing = [[400.0, 0.0, 0.0], [5000.0, 0.0, 0.0], [400.0, 10.0, 0.0]];
    let far = [[9000.0, 9000.0, 0.0], [9010.0, 9000.0, 0.0], [9000.0, 9010.0, 0.0]];
    let above = [[0.0, 0.0, 2000.0], [10.0, 0.0, 2000.0], [0.0, 10.0, 2000.0]];
    let picked: Vec<[[f32; 3]; 3]> = reaching(&[inside, crossing, far, above], [-CELL; 3], [CELL; 3]).collect();
    assert_eq!(picked, vec![inside, crossing]);
}

#[test]
fn the_grid_gives_the_triangles_the_whole_list_does() {
    let mut seed = 11;
    let mut unit = || next_unit(&mut seed) * 2.0 - 1.0;
    let mut soup: Vec<[[f32; 3]; 3]> = (0..400)
        .map(|_| {
            let corner = [unit() * 3000.0, unit() * 3000.0, unit() * 800.0];
            let size = unit().abs() * 900.0;
            [corner, [corner[0] + size * unit(), corner[1] + size * unit(), corner[2]], [corner[0], corner[1] + size * unit(), corner[2] + size * unit()]]
        })
        .collect();
    soup.push([[-1e6, -1e6, 0.0], [1e6, -1e6, 0.0], [0.0, 1e6, 1e6]]);
    soup.push([[CELL, 0.0, 0.0], [CELL, 10.0, 0.0], [CELL, 0.0, 10.0]]);
    let grid = TriangleGrid::new(soup.clone());
    assert_eq!(grid.wide.len(), 1);
    let centres: [[f32; 3]; 6] = [[0.0; 3], [2.0 * CELL, 0.0, 0.0], [-1234.5, 777.0, 100.0], [2900.0, -2900.0, -700.0], [9000.0, 9000.0, 0.0], [10.0, -20.0, 300.0]];
    for centre in centres {
        let (min, max) = (centre.map(|c| c - CELL), centre.map(|c| c + CELL));
        let linear: Vec<[[f32; 3]; 3]> = reaching(&soup, min, max).collect();
        assert_eq!(grid.reaching(min, max).collect::<Vec<_>>(), linear, "around {centre:?}");
    }
}
