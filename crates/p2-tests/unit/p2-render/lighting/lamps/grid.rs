use super::*;

fn polygon(surface: usize, poly_flags: u32, positions: Vec<[f32; 3]>) -> ModelPolygon {
    ModelPolygon { node: 0, surface, material: 0, poly_flags, normal: [0.0, 0.0, 1.0], positions, uvs: Vec::new() }
}

fn inside(surface: &ShadowSurface, polygons: &[ModelPolygon]) -> bool {
    polygons.iter().flat_map(|p| &p.positions).all(|&p| {
        let [u, v] = surface.texel(to_bevy(p));
        (-1e-3..surface.size[0] as f32).contains(&u) && (-1e-3..surface.size[1] as f32).contains(&v)
    })
}

#[test]
fn quad_gets_one_chart() {
    let quad = [polygon(3, 0, vec![[0.0, 0.0, 8.0], [64.0, 0.0, 8.0], [64.0, 40.0, 8.0], [0.0, 40.0, 8.0]])];
    let (surfaces, ids) = chart_polygons(&quad.iter().collect::<Vec<_>>());
    assert_eq!((surfaces.len(), ids), (1, vec![Some(0)]));
    let mut size = surfaces[0].size;
    size.sort_unstable();
    assert_eq!(size, [4, 5]);
    assert_eq!(surfaces[0].sides, Sides::One);
    assert!(inside(&surfaces[0], &quad));
}

#[test]
fn l_shape_on_one_plane_shares_a_chart() {
    let shape = [
        polygon(1, 0, vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 20.0, 0.0], [0.0, 20.0, 0.0]]),
        polygon(1, 0, vec![[0.0, 20.0, 0.0], [20.0, 20.0, 0.0], [20.0, 100.0, 0.0], [0.0, 100.0, 0.0]]),
    ];
    let (surfaces, ids) = chart_polygons(&shape.iter().collect::<Vec<_>>());
    assert_eq!((surfaces.len(), ids), (1, vec![Some(0), Some(0)]));
    assert_eq!(surfaces[0].size, [8, 8]);
    assert!(inside(&surfaces[0], &shape));
}

#[test]
fn two_sided_and_unlit() {
    let polygons = [
        polygon(0, poly_flags::TWO_SIDED, vec![[0.0; 3], [32.0, 0.0, 0.0], [0.0, 32.0, 0.0]]),
        polygon(2, poly_flags::UNLIT, vec![[0.0; 3], [32.0, 0.0, 0.0], [0.0, 32.0, 0.0]]),
        polygon(5, 0, vec![[0.0, 0.0, 50.0], [32.0, 0.0, 50.0], [0.0, 32.0, 50.0]]),
    ];
    let (surfaces, ids) = chart_polygons(&polygons.iter().collect::<Vec<_>>());
    assert_eq!(ids, vec![Some(0), None, Some(1)]);
    assert_eq!((surfaces[0].sides, surfaces[1].sides), (Sides::Two, Sides::One));
}

#[test]
fn texels_stay_inside_on_a_slanted_plane() {
    let slanted = [ModelPolygon {
        normal: [0.0, -0.6, 0.8],
        ..polygon(4, 0, vec![[-30.0, 10.0, 7.5], [70.0, 10.0, 7.5], [70.0, 90.0, 67.5], [-30.0, 90.0, 67.5]])
    }];
    let (surfaces, _) = chart_polygons(&slanted.iter().collect::<Vec<_>>());
    assert!(inside(&surfaces[0], &slanted));
    assert!(Vec3::from(surfaces[0].normal).dot(Vec3::from(surfaces[0].u)).abs() < 1e-5);
}

fn surface(size: [u32; 2]) -> ShadowSurface {
    ShadowSurface { origin: [10.0, 20.0, 30.0], u: [1.0, 0.0, 0.0], v: [0.0, 0.0, 1.0], normal: [0.0, -1.0, 0.0], size, sides: Sides::One }
}

#[test]
fn surfaces_are_cut_into_patches_row_by_row() {
    let (firsts, patches) = cut(&[surface([40, 17]), ShadowSurface { sides: Sides::Two, ..surface([3, 3]) }]);
    assert_eq!(firsts, [[0, 3, 0], [6, 1, 1]]);
    assert_eq!(patches.len(), 7);
    assert_eq!(patches[4], (0, [16, 16]));
    assert_eq!(patches[6], (1, [0, 0]));
}

#[test]
fn a_patch_box_is_its_texels_grown_by_a_guard_texel() {
    let last = patch_box(&surface([40, 10]), [32, 0]);
    assert_eq!(last.low, [10.0 + 31.0 * 16.0, 4.0, 14.0]);
    assert_eq!(last.high, [10.0 + 41.0 * 16.0, 36.0, 30.0 + 11.0 * 16.0]);
}
