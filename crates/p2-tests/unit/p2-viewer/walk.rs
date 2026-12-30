use std::path::PathBuf;

use p2_assets::{read_actor_location, read_level, read_model, read_terrain, read_texture, texture_heights};
use p2_collision::line_check;
use p2_package::{LoadedPackage, Loader};
use p2_script::{Layouts, Objects, Source};

use super::*;

#[test]
fn walk_on_church() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else {
        eprintln!("P2_GAME_DIR unset, skipping");
        return;
    };
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let map = loader.load("Church").unwrap();
    let LoadedPackage { package: pkg, data, .. } = loader.package(map);
    let mut layouts = Layouts::new(&loader);
    let mut terrains = Vec::new();
    for (index, export) in pkg.exports.iter().enumerate() {
        if pkg.object_name(export.class_index) == Some("TerrainInfo") {
            let layout = layouts.class_layout(Source { package: pkg, data }, index).unwrap();
            let mut terrain = read_terrain(pkg, data, export, &layout).unwrap();
            let source = Source { package: pkg, data };
            let heightmap = read_texture(&mut Objects::new(&loader), source, terrain.heightmap as usize - 1).unwrap();
            terrain.vertices = terrain.vertices_from_heights(&texture_heights(&heightmap).unwrap().2);
            terrains.push(terrain);
        }
    }
    let level = pkg.exports.iter().find(|e| pkg.object_name(e.class_index) == Some("Level")).unwrap();
    let level = read_level(pkg, data, level).unwrap();
    let model = read_model(pkg, data, &pkg.exports[level.model as usize - 1]).unwrap();
    let start = (0..pkg.exports.len())
        .find(|&i| pkg.object_name(pkg.exports[i].class_index) == Some("PlayerStart"))
        .map(|i| <[f32; 3]>::from(read_actor_location(&mut Objects::new(&loader), Source { package: pkg, data }, i).unwrap()))
        .unwrap();
    let world = WalkLevel::new(Arc::new(StaticCollision {
        model,
        terrains,
        meshes: Vec::new(),
        mesh_set: p2_collision::MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    }));

    let mut body = Body { center: start.into(), ..Body::default() };
    for _ in 0..60 {
        step(&world, &mut body, [0.0, 0.0], 1.0, false, 1.0 / 30.0);
    }
    assert!(body.grounded, "{body:?}");
    let settled = body.center[2];
    assert!((settled - (start[2] - 8.0)).abs() < 2.0, "{body:?}");

    let mut legs = Vec::new();
    for wish in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]] {
        let before = body.center;
        for _ in 0..30 {
            step(&world, &mut body, wish, 1.0, false, 1.0 / 30.0);
            assert!(body.center[2] > start[2] - 500.0, "fell through: {body:?}");
        }
        for _ in 0..30 {
            step(&world, &mut body, [0.0, 0.0], 1.0, false, 1.0 / 30.0);
        }
        assert!(body.grounded, "{wish:?}: {body:?}");
        legs.push(((body.center[0] - before[0]).powi(2) + (body.center[1] - before[1]).powi(2)).sqrt());
    }
    eprintln!("settled {settled}; legs walked {legs:?}");
    assert!(legs.iter().any(|&leg| (leg - 440.0).abs() < 5.0), "{legs:?}");

    let model = &world.collision.model;
    for angle in (0..8).map(|i| i as f32 * std::f32::consts::FRAC_PI_4) {
        let wish = [angle.cos(), angle.sin()];
        for _ in 0..300 {
            step(&world, &mut body, wish, 1.0, false, 1.0 / 30.0);
        }
        let c = body.center;
        let reach = c + Vector::new(wish[0] * (RADIUS - 2.0), wish[1] * (RADIUS - 2.0), 0.0);
        assert!(line_check(model, c, reach).is_none(), "too close to a wall at {angle}: {body:?}");
    }
}
