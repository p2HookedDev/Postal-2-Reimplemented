use super::*;
use super::super::sun_squares::SUN_SQUARES;

#[test]
fn a_lamp_lights_a_box_when_a_cell_the_box_reaches_lists_it() {
    let mut bake = lamp_bake(&[], 0, &[], &[None, None, None, None, Some(([30.0, 15.0, 15.0], 20.0))]);
    let inside = |x: f32| (Vec3::new(x, 10.0, 10.0), Vec3::new(x + 10.0, 20.0, 20.0));
    let lights = |bake: &LampBake, lamp: u32, (low, high): (Vec3, Vec3)| bake.listed(low, high).any(|listed| listed == lamp);
    let header = BookHeader { cell: 100.0, grid_sides: UVec3::new(2, 1, 1), cells_start: 10, ..BookHeader::default() };
    let records = [0, 1, 2, 3, 4, 4].map(|shadow_owner| LampRecord { shadow_owner, ..LampRecord::default() });
    let mut cells = vec![0; 129];
    cells[..3].copy_from_slice(&[11, 139, 2]);
    cells.extend([3, 5]);
    bake.keep_book(header, &records, &cells);
    assert!(lights(&bake, 3, inside(10.0)) && lights(&bake, 5, inside(10.0)) && !lights(&bake, 4, inside(10.0)));
    assert_eq!((bake.shadow_owner(5), bake.shadow_owner(3), bake.shadow_owner(9)), (4, 3, 9));
    assert!(!lights(&bake, 3, inside(110.0)), "the second cell lists no lamp");
    assert!(lights(&bake, 3, inside(95.0)), "a box over both cells takes the first cell's lamps");
    assert!(lights(&bake, 3, inside(-5.0)) && !lights(&bake, 3, inside(-50.0)) && !lights(&bake, 3, inside(250.0)), "outside the grid no lamp is listed");
    assert_eq!(bake.listed(Vec3::new(95.0, 10.0, 10.0), Vec3::new(150.0, 20.0, 20.0)).collect::<Vec<_>>(), [3, 5]);
    assert_eq!(bake.listed(Vec3::new(110.0, 10.0, 10.0), Vec3::new(250.0, 20.0, 20.0)).count(), 0);
}

#[test]
fn a_lamp_fades_out_between_21_and_30_radii_from_the_eye() {
    let fade = |distance: f32| eye_fade(Vec3::new(distance, 0.0, 0.0), 10.0, Vec3::ZERO);
    assert_eq!((fade(0.0), fade(210.0), fade(300.0), fade(400.0)), (1.0, 1.0, 0.0, 0.0));
    assert!((fade(255.0) - 0.5).abs() < 1e-5);
}

#[test]
fn a_box_is_near_a_sphere_only_within_its_radius() {
    let held = point_bounds([[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 5.0]]);
    assert_eq!(held, Bounds { min: Vector::new(0.0, 0.0, 0.0), max: Vector::new(10.0, 10.0, 5.0) });
    assert!(box_near_sphere(held, [13.0, 5.0, 2.0], 3.0));
    assert!(!box_near_sphere(held, [13.0, 14.0, 2.0], 3.0));
    assert_eq!(point_bounds([[1.0, 2.0, 3.0, 9.0, 9.0]]), Bounds { min: Vector::new(1.0, 2.0, 3.0), max: Vector::new(1.0, 2.0, 3.0) });
}

fn fixed_cut(cutoff: f32) -> FixedCut {
    FixedCut { switch: None, image: Handle::default(), cutoff, uv: Vec::new(), stage_size: None }
}

#[test]
fn every_owner_gets_its_casters_and_a_joined_lamp_none() {
    let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
    let leaf = [[900.0, 0.0, 0.0, 0.0, 0.0], [900.0, 5.0, 0.0, 1.0, 0.0], [900.0, 0.0, 5.0, 0.0, 1.0]];
    let masked = [MaskedCaster { cut: fixed_cut(0.5), triangles: vec![leaf] }];
    let bake = lamp_bake(&[near], 1, &masked, &[Some(([0.0; 3], 100.0)), Some(([0.0; 3], 100.0)), None, Some(([900.0, 0.0, 0.0], 100.0))]);
    assert_eq!(bake.solid_casters().collect::<Vec<_>>(), [Some(vec![0, 1, 2]), Some(vec![0, 1, 2]), None, Some(vec![])]);
    assert_eq!((0..4).map(|lamp| bake.casters(lamp).map(|casters| casters.faces)).collect::<Vec<_>>(), [Some([0, 3, 3, 3, 3, 3, 3]), Some([3, 6, 6, 6, 6, 6, 6]), None, Some([6; 7])]);
    assert_eq!(bake.casters(3).map(|casters| bake.masked_of(casters).len()), Some(1), "the far lamp holds the leaf");
}

#[test]
fn a_stored_bake_restores_its_indices_and_masked_vertices() {
    let triangle = |x: f32| [[x, 0.0, 0.0], [x, 5.0, 0.0], [x, 0.0, 5.0]];
    let world: Vec<_> = [900.0, 10.0, 20.0, -30.0, 2000.0].map(triangle).to_vec();
    let leaf = |x: f32| [[x, 0.0, 0.0, 0.0, 0.0], [x, 5.0, 0.0, 1.0, 0.0], [x, 0.0, 5.0, 0.0, 1.0]];
    let mut masked = [
        MaskedCaster { cut: fixed_cut(0.5), triangles: vec![leaf(5.0), leaf(950.0), leaf(-40.0)] },
        MaskedCaster { cut: fixed_cut(0.25), triangles: vec![leaf(1990.0), leaf(15.0)] },
    ];
    let fresh = lamp_bake(&world, world.len(), &masked, &[Some(([0.0; 3], 100.0)), Some(([2000.0, 0.0, 0.0], 50.0)), Some(([0.0; 3], 0.0))]);
    assert_eq!(fresh.masked_vertices.len(), 12 + 15, "the lamps' four triangles, then every one for the sun");
    assert_eq!(fresh.sun_masked().iter().map(|range| (range.group, range.first, range.count)).collect::<Vec<_>>(), [(0, 12, 9), (1, 21, 6)]);
    let stored = postcard::to_stdvec(&fresh).unwrap();
    let mut loaded: LampBake = postcard::from_bytes(&stored).unwrap();
    assert!(loaded.masks.is_empty());
    masked[1].cut.uv.push(p2_assets::UvModifier::Scaler { scale: [2.0, 3.0], offset: [0.0, 8.0] });
    loaded.restore(&world, world.len(), &masked);
    assert_eq!(loaded.masks, [fixed_cut(0.5), masked[1].cut.clone()]);
    assert_ne!(loaded.masks, fresh.masks);
    for range in &loaded.masked_ranges {
        let vertices = &loaded.masked_vertices[range.first as usize..(range.first + range.count) as usize];
        assert!(vertices.iter().all(|vertex| vertex[5] == range.group as f32));
    }
    assert_eq!(loaded.indices, fresh.indices);
    assert_eq!(loaded.masked_vertices, fresh.masked_vertices);
    assert_eq!(loaded.vertices, fresh.vertices);
    assert!(stored.len() < 4 * fresh.indices.len() + 24 * fresh.masked_vertices.len(), "{} bytes", stored.len());
}

#[test]
fn a_lamp_gets_only_triangles_in_its_reach() {
    let near = [[10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [10.0, 0.0, 5.0]];
    let far = [[900.0, 0.0, 0.0], [900.0, 5.0, 0.0], [900.0, 0.0, 5.0]];
    let bake = lamp_bake(&[far, near], 2, &[], &[Some(([0.0; 3], 100.0))]);
    assert_eq!(bake.casters(0).map(|casters| casters.faces), Some([0, 3, 3, 3, 3, 3, 3]));
    assert_eq!(bake.indices, [3, 4, 5]);
    assert_eq!(bake.vertices.len(), 6);
}

#[test]
fn each_faces_casters_hold_every_triangle_its_tile_sees() {
    let mut seed = 0x2545_f491_u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let (lamp, radius) = ([5.0, -3.0, 7.0], 300.0);
    let triangles: Vec<[[f32; 3]; 3]> = (0..400)
        .map(|_| {
            let first: [f32; 3] = std::array::from_fn(|axis| lamp[axis] + 250.0 * random());
            let size = 80.0 * random().abs();
            [first, std::array::from_fn(|axis| first[axis] + size * random()), std::array::from_fn(|axis| first[axis] + size * random())]
        })
        .collect();
    let bake = lamp_bake(&triangles, triangles.len(), &[], &[Some((lamp, radius))]);
    let reach = FACE_REACH;
    let casters = bake.casters(0).unwrap();
    let mut listed = 0;
    for (face, [right, up, axis]) in FACE_AXES.iter().map(|axes| axes.map(Vec3::from)).enumerate() {
        let held: Vec<u32> = bake.indices[casters.faces[face] as usize..casters.faces[face + 1] as usize].iter().step_by(3).map(|first| first / 3).collect();
        listed += held.len();
        for (index, triangle) in (0u32..).zip(&triangles) {
            let [a, b, c] = triangle.map(|corner| Vec3::from(corner) - Vec3::from(lamp));
            let seen = (0..=12).flat_map(|i| (0..=12 - i).map(move |j| (i as f32 / 12.0, j as f32 / 12.0))).any(|(i, j)| {
                let point = a + (b - a) * i + (c - a) * j;
                let along = point.dot(axis);
                point.length() <= radius && along > 0.0 && point.dot(right).abs() <= reach * along && point.dot(up).abs() <= reach * along
            });
            assert!(!seen || held.contains(&index), "face {face}: triangle {index}");
        }
    }
    let all = bake.solid_casters().next().flatten().unwrap().len() / 3;
    assert!(all > 100 && listed < 2 * all, "{listed} face entries for {all} triangles");
}

#[test]
fn each_face_looks_along_its_own_axis_and_covers_a_different_direction() {
    for (face, [x, y, z]) in FACE_AXES.iter().enumerate() {
        let cross = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
        let dot: f32 = (0..3).map(|axis| cross[axis] * z[axis]).sum();
        assert!(dot.abs() > 0.99, "face {face}");
    }
    for (index, a) in FACE_AXES.iter().enumerate() {
        assert!(FACE_AXES[index + 1..].iter().all(|b| a[2] != b[2]));
    }
}

#[test]
fn a_sun_square_draws_every_triangle_its_footprint_along_the_light_touches_and_skips_the_columns_it_misses() {
    use super::super::sun_squares::{low_sun, place_squares, sun_of};
    let mut triangles: Vec<[[f32; 3]; 3]> = (0..40)
        .flat_map(|x| (0..40).map(move |z| (x, z)))
        .map(|(x, z)| {
            let (x, y, z) = (x as f32 * 200.0 - 4000.0, ((x * 7 + z * 13) % 11) as f32 * 150.0, z as f32 * 200.0 - 4000.0);
            [[x, y, z], [x + 120.0, y + 40.0, z], [x, y + 80.0, z + 120.0]]
        })
        .collect();
    triangles.sort_by_key(|triangle| triangle_cell(&triangle.map(Vec3::from)));
    let leaves = triangles.iter().rev().map(|triangle| triangle.map(|[x, y, z]| [x, y, z, 0.0, 0.0])).collect();
    let bake = lamp_bake(&triangles, triangles.len(), &[MaskedCaster { cut: fixed_cut(0.5), triangles: leaves }], &[]);
    let leaves: Vec<[[f32; 3]; 3]> = bake.masked_vertices.as_chunks::<3>().0.iter().map(|corners| corners.map(|[x, y, z, ..]| [x, y, z])).collect();
    let square = place_squares(&sun_of(low_sun(), &[1024.0]), Vec3::ZERO, &[None; SUN_SQUARES])[0].unwrap();
    let mut near = SunNear::default();
    bake.sun_near(|center, half| square.rect(center, half).is_some(), &mut near);
    let mut drawn = Vec::new();
    bake.sun_ranges(&near, |center, half| square.rect(center, half).is_some(), &mut drawn);
    let touches = |triangle: &[[f32; 3]; 3]| {
        let uvs = triangle.map(|corner| square.uv(Vec3::from(corner)));
        let (low, high) = (uvs[0].min(uvs[1]).min(uvs[2]), uvs[0].max(uvs[1]).max(uvs[2]));
        low.cmplt(bevy::math::Vec2::ONE).all() && high.cmpgt(bevy::math::Vec2::ZERO).all()
    };
    for (group, casters) in [(None, &triangles), (Some(0), &leaves)] {
        let (mut touched, mut kept) = (0, 0);
        for (first, triangle) in (0u32..).step_by(3).zip(casters) {
            let held = drawn.iter().any(|(drawn_group, range)| *drawn_group == group && range.contains(&first));
            assert!(held || !touches(triangle), "group {group:?} triangle at vertex {first}");
            (touched, kept) = (touched + usize::from(touches(triangle)), kept + usize::from(held));
        }
        assert!(touched > 0 && kept < casters.len() / 2, "the square draws {kept} of {} of group {group:?}, {touched} touching", casters.len());
    }
}
