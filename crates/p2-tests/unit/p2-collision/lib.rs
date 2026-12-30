use super::*;

pub(crate) fn test_terrain() -> Terrain {
    let (width, height) = (9, 7);
    let mut terrain = Terrain {
        width,
        height,
        heightmap: 0,
        scale: Vector::new(64.0, 48.0, 64.0),
        location: Vector::new(100.0, -50.0, 20.0),
        vertices: Vec::new(),
        vertex_colors: Vec::new(),
        quad_visibility: vec![-1; (width * height).div_ceil(32)],
        edge_turn: vec![0; (width * height).div_ceil(32)],
        layers: Vec::new(),
        sector_size: 16,
        inverted: false,
        deco_layers: Vec::new(),
    };
    for quad in (0..width * height).filter(|quad| (quad % width + quad / width) % 2 == 0) {
        terrain.edge_turn[quad / 32] |= 1 << (quad % 32);
    }
    let hidden = 3 * width + 4;
    terrain.quad_visibility[hidden / 32] &= !(1 << (hidden % 32));
    let heights: Vec<u16> = (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            (32767.0 + 300.0 * (x * 1.3).sin() + 200.0 * (y * 0.7).cos()) as u16
        })
        .collect();
    terrain.vertices = terrain.vertices_from_heights(&heights);
    terrain
}

pub(crate) fn at(cx: f32, cy: f32, z: f32) -> Vector {
    Vector::new(100.0 + (cx - 4.0) * 64.0, -50.0 + (cy - 3.0) * 48.0, 20.0 + z)
}

pub(crate) fn test_segments(count: usize) -> Vec<(Vector, Vector)> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |low: f32, high: f32| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        low + (high - low) * ((state >> 40) as f32 / 16_777_216.0)
    };
    (0..count)
        .map(|i| {
            let (za, zb) = (random(-150.0, 250.0), random(-250.0, 150.0));
            match i % 8 {
                0 => (at(random(-2.0, 10.0), random(-2.0, 8.0), za), at(random(-2.0, 10.0), random(-2.0, 8.0), zb)),
                1 => {
                    let (cx, cy) = (random(-1.0, 9.0), random(-1.0, 7.0));
                    let (cx, cy) = if i % 16 == 1 { (cx.floor(), cy.floor()) } else { (cx, cy) };
                    (at(cx, cy, 250.0), at(cx, cy, -250.0))
                }
                2 => {
                    let cx = random(-1.0, 10.0).floor();
                    (at(cx, random(-2.0, 8.0), za), at(cx, random(-2.0, 8.0), zb))
                }
                3 => {
                    let cy = random(-1.0, 8.0).floor();
                    (at(random(-2.0, 10.0), cy, za), at(random(-2.0, 10.0), cy, zb))
                }
                4 => {
                    let (cx, cy, n) = (random(-1.0, 9.0).floor(), random(-1.0, 7.0).floor(), random(1.0, 6.0).floor());
                    let ny = if random(0.0, 1.0) < 0.5 { n } else { -n };
                    (at(cx, cy, za), at(cx + n, cy + ny, zb))
                }
                5 => (at(random(-30.0, -1.5), random(-5.0, 10.0), za), at(random(-30.0, -1.5), random(-5.0, 10.0), zb)),
                6 => {
                    let inside = at(random(0.0, 8.0), random(0.0, 6.0), za);
                    let outside = at(random(-40.0, 50.0), random(-40.0, 50.0), zb);
                    if i % 16 == 6 { (inside, outside) } else { (outside, inside) }
                }
                _ => {
                    let (cx, cy, z) = (random(0.0, 8.0), random(0.0, 6.0), random(-130.0, 150.0));
                    (at(cx, cy, z), at(cx + random(-0.01, 0.01), cy + random(-0.01, 0.01), z - random(0.0, 3.0)))
                }
            }
        })
        .collect()
}

#[test]
fn static_strip_keeps_section_slots_for_visual_queries() {
    let strip = p2_assets::MeshSection {
        is_strip: true, first_index: 0, min_vertex_index: 0, max_vertex_index: 3, num_triangles: 2, num_primitives: 2,
    };
    let [a, b, c, d] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let mesh = StaticMesh {
        positions: vec![a, b, c, d], indices: vec![0, 1, 2, 3, 0, 3, 2],
        sections: vec![strip, p2_assets::MeshSection { is_strip: false, first_index: 4, num_primitives: 1, ..strip }],
        ..StaticMesh::default()
    };
    let placed = MeshCollision::new(&mesh, Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO);
    assert_eq!(placed.triangles(), &[[a, b, c], [c, b, d], [a, d, c]]);
    assert_eq!([0, 1, 2].map(|i| placed.slot(i)), [Some(0), Some(0), Some(1)]);
}

fn test_mesh_triangles() -> Vec<[[f32; 3]; 3]> {
    let mut triangles: Vec<[[f32; 3]; 3]> = test_segments(400).into_iter().map(|(a, b)| [a.into(), b.into(), (a + Vector::new(40.0, 0.0, 40.0)).into()]).collect();
    let terrain = test_terrain();
    for y in 0..terrain.height - 1 {
        for x in 0..terrain.width - 1 {
            for triangle in terrain.quad_triangles(x, y) {
                triangles.push(triangle.map(|i| terrain.vertices[i]));
            }
        }
    }
    triangles.extend_from_within(..);
    triangles
}

fn mesh_line_check_scan(meshes: &[MeshCollision], start: Vector, end: Vector) -> Option<(Hit, usize, usize)> {
    let mut best: Option<(f32, Vector, usize, usize)> = None;
    for (index, mesh) in meshes.iter().enumerate() {
        for (triangle, tri) in mesh.triangles.iter().enumerate() {
            let [a, b, c] = tri.map(Vector::from);
            if let Some(t) = segment_triangle(start, end, a, b, c)
                && best.is_none_or(|(best, ..)| t < best)
            {
                best = Some((t, facing(triangle_normal(a, b, c), start, end), index, triangle));
            }
        }
    }
    best.map(|(time, normal, index, triangle)| (Hit { time, location: start.lerp(end, time), normal }, index, triangle))
}

#[test]
fn line_walk_finds_the_first_hit_of_a_scan() {
    let one = Vector::new(1.0, 1.0, 1.0);
    let local = test_mesh_triangles();
    let straight = MeshCollision::placed(&local, Vector::ZERO, Rotator::ZERO, one, Vector::ZERO);
    let turned = MeshCollision::placed(&local, Vector::new(30.0, -20.0, 10.0), Rotator::new(1500, 6000, -900), one, Vector::ZERO);
    let sets = [vec![straight.clone()], vec![turned.clone()], vec![turned, straight]];
    let mut hits = 0;
    for meshes in &sets {
        for (start, end) in test_segments(4000) {
            let walk = mesh_line_check_at(meshes, start, end);
            let scan = mesh_line_check_scan(meshes, start, end);
            match (walk, scan) {
                (None, None) => {}
                (Some((w, wm, wt)), Some((s, sm, st))) if (w.time - s.time).abs() < 1e-5 && (w.time != s.time || (wm, wt) == (sm, st)) => hits += 1,
                _ => panic!("{start:?} -> {end:?}: walk {walk:?}, scan {scan:?}"),
            }
        }
    }
    assert!(hits > 100, "{hits} hits");
}

#[test]
fn cached_lines_agree_with_a_scan_of_each_owners_triangles() {
    let faces = test_mesh_triangles();
    let shapes = [
        (1, Primitive::Brush, 0.25, Rotator::ZERO),
        (2, Primitive::StaticMesh, 0.0, Rotator::ZERO),
        (3, Primitive::Brush, 8.0, Rotator::new(1500, 6000, -900)),
    ].map(|(owner, primitive, z, turn)| {
        let placed = MeshCollision::placed(&faces, Vector::new(0.0, 0.0, z), turn, Vector::new(1.0, 1.0, 1.0), Vector::ZERO);
        let shape = placed.with_slots((0..faces.len() as u32).collect::<Vec<_>>());
        StaticShape { shape: std::sync::Arc::new(shape), primitive, owner }
    });
    let world = StaticWorld::default().with_shapes(shapes.to_vec(), Vec::new());
    let mut winners = [0; 4];
    for (start, end) in test_segments(1024) {
        let scan = shapes.iter().filter_map(|s| {
            let (raw, _, triangle) = mesh_line_check_scan(std::slice::from_ref(&s.shape), start, end)?;
            let units = line_pull_back_units(s.primitive, (end - start).size());
            Some((s.owner, pull_back(start, end, raw, units), Some(HitSurface::Mesh(triangle as u32))))
        }).min_by(|a, b| a.1.time.total_cmp(&b.1.time));
        let cached = world.mesh_contact(start, end, Vector::ZERO, |_| true);
        assert_eq!(cached, scan, "{start:?} to {end:?}");
        winners[cached.map_or(0, |(owner, ..)| owner as usize)] += 1;
    }
    assert!(winners.iter().all(|&count| count > 0), "{winners:?}");
}

#[test]
fn a_shape_placed_again_finds_what_a_new_one_finds() {
    let (one, local) = (Vector::new(1.0, 1.0, 1.0), test_mesh_triangles());
    let (location, rotation, extent) = (Vector::new(30.0, -20.0, 10.0), Rotator::new(1500, 6000, -900), Vector::new(8.0, 8.0, 12.0));
    let mut moved = MeshCollision::placed(&local, Vector::ZERO, Rotator::ZERO, one, Vector::ZERO);
    moved.place_again(&local, location, rotation, one, Vector::ZERO);
    let fresh = MeshCollision::placed(&local, location, rotation, one, Vector::ZERO);
    assert_eq!(moved.triangles(), fresh.triangles());
    assert_eq!(moved.bounds(), fresh.bounds());
    let mut hits = 0;
    for (start, end) in test_segments(2000) {
        let line = mesh_line_check_at([&moved], start, end);
        assert_eq!(line, mesh_line_check_at([&fresh], start, end), "{start:?} -> {end:?}");
        assert_eq!(mesh_box_check([&moved], start, end, extent), mesh_box_check([&fresh], start, end, extent), "{start:?} -> {end:?}");
        hits += usize::from(line.is_some());
    }
    assert!(hits > 100, "{hits} hits");
}

#[test]
fn a_mesh_set_finds_the_hit_of_the_mesh_list() {
    let one = Vector::new(1.0, 1.0, 1.0);
    let local = test_mesh_triangles();
    let mut meshes: Vec<MeshCollision> = local.chunks(37).map(|chunk| MeshCollision::placed(chunk, Vector::ZERO, Rotator::ZERO, one, Vector::ZERO)).collect();
    meshes.push(MeshCollision::placed(Vec::<[[f32; 3]; 3]>::new(), Vector::ZERO, Rotator::ZERO, one, Vector::ZERO));
    meshes.push(MeshCollision::placed(&local, Vector::new(30.0, -20.0, 10.0), Rotator::new(1500, 6000, -900), one, Vector::ZERO));
    meshes.extend_from_within(..);
    meshes.rotate_left(5);
    let set = MeshSet::new(&meshes);
    let (mut hits, mut late_twins) = (0, 0);
    for (start, end) in test_segments(4000) {
        let list = mesh_line_check_at(&meshes, start, end);
        assert_eq!(set.line_check_at(&meshes, start, end), list, "{start:?} -> {end:?}");
        if let Some((hit, index, _)) = list {
            hits += 1;
            late_twins += usize::from(mesh_line_check_at(&meshes[index + 1..], start, end).is_some_and(|(later, ..)| later.time == hit.time));
        }
    }
    assert!(hits > 100 && late_twins > 100, "{hits} hits, {late_twins} ties");
}

#[test]
fn line_walk_keeps_grazing_hits() {
    let one = Vector::new(1.0, 1.0, 1.0);
    let turned = MeshCollision::placed(test_mesh_triangles(), Vector::ZERO, Rotator::new(1500, 6000, -900), one, Vector::ZERO);
    let mut hits = 0;
    for &tri in turned.triangles() {
        let mesh = MeshCollision::placed([tri], Vector::ZERO, Rotator::ZERO, one, Vector::ZERO);
        let [a, b, c] = tri.map(Vector::from);
        let (middle, along, normal) = ((a + b + c) * (1.0 / 3.0), (b - a) * 0.5, triangle_normal(a, b, c));
        let tilted = [0.0, 1e-4, 1e-2, 1.0].map(|tilt| (middle - along + normal * tilt, middle + along - normal * tilt));
        for (start, end) in tilted.into_iter().chain([(a + normal * 50.0, a - normal * 50.0)]) {
            let walk = mesh_line_check_at([&mesh], start, end);
            assert_eq!(walk, mesh_line_check_scan(std::slice::from_ref(&mesh), start, end), "{start:?} -> {end:?}");
            hits += usize::from(walk.is_some());
        }
    }
    assert!(hits > 100, "{hits} hits");
}

fn terrain_line_check_scan(terrain: &Terrain, start: Vector, end: Vector) -> Option<Hit> {
    let (width, height) = (terrain.width, terrain.height);
    if terrain.vertices.len() != width * height || width < 2 || height < 2 {
        return None;
    }
    let cell = |p: Vector, axis: usize, size: usize| {
        (p[axis] - terrain.location[axis]) / terrain.scale[axis] + (size / 2) as f32
    };
    let range = |axis: usize, size: usize| {
        let (a, b) = (cell(start, axis, size), cell(end, axis, size));
        let low = (a.min(b) - CELL_MARGIN).floor().max(0.0) as usize;
        let high = (a.max(b).ceil().max(0.0) as usize).min(size - 2);
        low..=high
    };
    let mut best: Option<(f32, Vector)> = None;
    for y in range(1, height) {
        for x in range(0, width) {
            for triangle in terrain.quad_triangles(x, y) {
                let [a, b, c] = triangle.map(|i| Vector::from(terrain.vertices[i]));
                if let Some(t) = segment_triangle(start, end, a, b, c)
                    && best.is_none_or(|(best, _)| t < best)
                {
                    best = Some((t, facing(triangle_normal(a, b, c), start, end)));
                }
            }
        }
    }
    best.map(|(time, normal)| Hit { time, location: start.lerp(end, time), normal })
}

#[test]
fn terrain_walk_matches_the_scan() {
    let terrain = test_terrain();
    let mut hits = 0;
    for (i, (start, end)) in test_segments(4000).into_iter().enumerate() {
        let (walk, scan) = (terrain_line_check(&terrain, start, end, Sides::Both), terrain_line_check_scan(&terrain, start, end));
        match (walk, scan) {
            (None, None) => {}
            (Some(w), Some(s)) if (w.time - s.time).abs() < 1e-5 && w.normal == s.normal => hits += 1,
            _ => panic!("segment {i} {start:?} -> {end:?}: walk {walk:?}, scan {scan:?}"),
        }
    }
    assert!((400..3600).contains(&hits), "{hits} hits");
}

#[test]
fn terrain_rows_follow_the_line() {
    let terrain = test_terrain();
    let rows: Vec<_> = terrain_rows(&terrain, at(2.5, 3.5, 300.0), at(2.5, 3.5, -300.0), [0.0; 2]).collect();
    assert_eq!(rows, vec![(0.0, 3, 2..=2)]);
    assert!(terrain_rows(&terrain, at(-5.0, 1.0, 0.0), at(-1.5, 6.0, 0.0), [0.0; 2]).next().is_none());
    assert!(terrain_rows(&terrain, at(1.0, 7.5, 0.0), at(6.0, 9.0, 0.0), [0.0; 2]).next().is_none());
    let diagonal: usize = terrain_rows(&terrain, at(0.2, 0.1, 0.0), at(7.9, 5.9, 0.0), [0.0; 2]).map(|(_, _, xs)| xs.count()).sum();
    assert!(diagonal <= 18, "{diagonal} quads");
    let back: Vec<usize> = terrain_rows(&terrain, at(7.9, 5.9, 0.0), at(0.2, 0.1, 0.0), [0.0; 2]).map(|(_, y, _)| y).collect();
    assert_eq!(back, [5, 4, 3, 2, 1, 0]);
}

fn adjacent_quads() -> Model {
    let node = |vert_pool: usize, coplanar: Option<usize>| BspNode {
        plane: [0.0, 0.0, 1.0, 0.0],
        node_flags: 0,
        vert_pool,
        surface: 0,
        back: None,
        front: None,
        coplanar,
        collision_bound: None,
        render_bound: None,
        zones: [0; 2],
        num_vertices: 4,
        leaves: [-1; 2],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    let surface = p2_assets::BspSurface { material: 0, poly_flags: 0, base: 0, normal: 0, texture_u: 0, texture_v: 0, brush_poly: None, actor: 0, plane: [0.0, 0.0, 1.0, 0.0], light_map_scale: 32.0 };
    let points = vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 100.0, 0.0], [0.0, 100.0, 0.0], [200.0, 0.0, 0.0], [200.0, 100.0, 0.0]];
    let verts = [0, 1, 2, 3, 1, 2, 5, 4].map(|point| p2_assets::Vert { point, side: None }).to_vec();
    Model { points, verts, nodes: vec![node(0, Some(1)), node(4, None)], surfaces: vec![surface], ..Model::default() }
}

#[test]
fn collision_triangles_keep_their_chain_when_bad_polygons_are_skipped() {
    let mut model = adjacent_quads();
    assert_eq!(model_triangle_heads(&model), [0; 4]);
    model.nodes.push(BspNode { vert_pool: usize::MAX, ..model.nodes[1] });
    model.nodes.push(model.nodes[0]);
    model.nodes[3].coplanar = None;
    model.verts[7].point = model.points.len();
    let triangles = model_triangles(&model);
    assert_eq!(triangles.len(), 4);
    assert_eq!(triangles[..2], triangles[2..]);
    assert_eq!(model_triangle_heads(&model), [0, 0, 3, 3]);
    model.nodes[1].coplanar = Some(0);
    assert_eq!(model_triangle_heads(&model), [0, 0, 3, 3]);
}

#[test]
fn the_coplanar_polygon_holding_the_point_is_found() {
    let model = adjacent_quads();
    assert_eq!(coplanar_node_at(&model, 0, Vector::new(50.0, 50.0, 0.5)), Some(0));
    assert_eq!(coplanar_node_at(&model, 0, Vector::new(150.0, 50.0, -0.5)), Some(1));
    assert_eq!(coplanar_node_at(&model, 0, Vector::new(250.0, 50.0, 0.0)), None);
}
