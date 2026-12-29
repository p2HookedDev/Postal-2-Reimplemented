use super::*;
use crate::lighting::LUMINANCE;

#[test]
fn a_rows_span_is_its_covered_run_whatever_the_guess() {
    for (start, end) in (0..8).flat_map(|start| (start - 1..8).map(move |end| (start, end))) {
        let covered = |x: i32| (start..=end).contains(&x);
        let truth = (start <= end).then_some((start, end));
        for guess in (-2..10).flat_map(|first| (-2..10).map(move |last| (first, last))) {
            assert_eq!(row_span(0, 7, guess, covered), truth, "run {start}..={end}, guess {guess:?}");
        }
    }
}
#[test]
fn a_lamps_zone_mask_holds_one_of_a_patchs_zones_exactly_where_its_portals_reach_the_patch() {
    let lamps = [vec![1, 3], Vec::new(), vec![31, 32, 255]];
    let patches = [[14, 14], [3, 3], [0, 0], [14, 3], [32, 32], [255, 7], [31, 0], [33, 33], [7, 0]];
    let reaches = |zones: &[u8], sides: &[u8; 2]| zones.is_empty() || sides.iter().any(|&zone| zone == 0 || zones.contains(&zone));
    for (lamp, zones) in lamps.iter().enumerate() {
        let mask = zone_mask(zones);
        for (patch, sides) in patches.iter().enumerate() {
            let held = sides.iter().any(|&zone| mask[usize::from(zone / 32)] >> (zone % 32) & 1 != 0);
            assert_eq!(held, reaches(zones, sides), "lamp {lamp}, patch {patch}");
        }
    }
}

fn wall(at: f32) -> Vec<[f32; 3]> {
    vec![[at, -4000.0, -4000.0], [at, 4000.0, -4000.0], [at, 4000.0, 4000.0], [at, -4000.0, -4000.0], [at, 4000.0, 4000.0], [at, -4000.0, 4000.0]]
}

fn open_lamp(position: [f32; 3], radius: f32, shadow_owner: u32) -> CellLamp<'static> {
    CellLamp { position, falloff: LampFalloff { range: radius, spot: None }, strength: 1.0, shadow_owner, shadow: None }
}

fn owner_at(position: Vec3, shadow_size: f32, casters: &[u32]) -> CellLamp<'_> {
    let record = LampRecord { position, radius: 1000.0, color: Vec3::ONE, shadow_reach: 1000.0, shadow_size, ..LampRecord::default() };
    CellLamp::of(&record, 16, Some(casters))
}

fn cells_of(vertices: &[[f32; 3]], shadow_size: f32) -> LampCells {
    let casters: Vec<u32> = (0..vertices.len() as u32).collect();
    lamp_cells(vertices, &[owner_at(Vec3::ZERO, shadow_size, &casters)], 128.0, None)
}

fn cell_at(cells: &LampCells, point: [f32; 3]) -> usize {
    cells.index(std::array::from_fn(|axis| ((point[axis] - cells.origin[axis]) / cells.cell) as u32))
}

#[test]
fn a_lamp_in_the_open_is_listed_in_every_cell_it_reaches_and_no_other() {
    let cells = cells_of(&[], 0.0);
    assert_eq!(cells.dims, [16, 16, 16]);
    assert_eq!(cells.lamps.of(cell_at(&cells, [10.0, 10.0, 10.0])), [0]);
    assert_eq!(cells.lamps.of(cell_at(&cells, [900.0, 10.0, 10.0])), [0]);
    assert!(cells.lamps.of(cell_at(&cells, [900.0, 900.0, 900.0])).is_empty());
}

#[test]
fn a_cell_lists_its_strongest_lamp_first() {
    let lamp = |x: f32, strength: f32, shadow_owner: u32| CellLamp { strength, ..open_lamp([x, 0.0, 0.0], 1000.0, shadow_owner) };
    let cells = lamp_cells(&[], &[lamp(0.0, 0.5, 0), lamp(0.0, 2.0, 1), lamp(800.0, 1.0, 2)], 128.0, None);
    assert_eq!(cells.lamps.of(cell_at(&cells, [10.0, 10.0, 10.0])), [1, 0, 2]);
    assert_eq!(cells.lamps.of(cell_at(&cells, [790.0, 10.0, 10.0])), [2, 1, 0]);
}

#[test]
fn a_cell_lists_a_spot_and_its_fill_together_at_the_spots_place() {
    let spot = spot_record(Vec3::NEG_Z, 0.5, 4.0);
    let fill = LampRecord { position: LAMP_AT + Vec3::X * 20.0, radius: 1000.0, color: Vec3::splat(0.1), ..LampRecord::default() };
    let other = LampRecord { position: LAMP_AT - Vec3::Z * 300.0, radius: 1000.0, color: Vec3::ONE, shadow_owner: 2, ..LampRecord::default() };
    let lamps = [spot, fill, other].map(|record| CellLamp::of(&record, 0, None));
    let cells = lamp_cells(&[], &lamps, 128.0, None);
    assert_eq!(cells.lamps.of(cell_at(&cells, (LAMP_AT - Vec3::Z * 200.0).to_array())), [0, 1, 2]);
}

#[test]
fn a_lamp_behind_a_wall_leaves_the_far_rooms_cells() {
    let cells = cells_of(&wall(300.0), 12.0);
    for before in [[200.0, 10.0, 10.0], [300.0, 10.0, 10.0], [-900.0, 10.0, 10.0]] {
        assert_eq!(cells.lamps.of(cell_at(&cells, before)), [0], "{before:?}");
    }
    for far in [[600.0, 10.0, 10.0], [900.0, 10.0, 10.0], [800.0, 300.0, -300.0]] {
        assert!(cells.lamps.of(cell_at(&cells, far)).is_empty(), "{far:?}");
    }
}

#[test]
fn a_cell_within_twice_the_shadow_size_of_a_lit_area_stays_listed() {
    let (vertices, behind_the_wall) = (wall(300.0), [600.0, 10.0, 10.0]);
    let soft = cells_of(&vertices, 32.0);
    assert_eq!(soft.lamps.of(cell_at(&soft, behind_the_wall)), [0], "the cell is listed from a margin of 48 units");
    let casters: Vec<u32> = (0..6).collect();
    let lamp = owner_at(Vec3::ZERO, 32.0, &casters);
    let once = lamp_cells(&vertices, &[CellLamp { shadow: lamp.shadow.map(|shadow| CellShadow { margin: 32.0, ..shadow }), ..lamp }], 128.0, None);
    assert!(once.lamps.of(cell_at(&once, behind_the_wall)).is_empty());
}

#[test]
fn a_doorway_lets_the_lamp_into_the_cells_it_shines_on_through_it() {
    let mut vertices = Vec::new();
    for (y0, y1, z0, z1) in [(-4000.0, -100.0, -4000.0, 4000.0), (100.0, 4000.0, -4000.0, 4000.0), (-100.0, 100.0, 100.0, 4000.0), (-100.0, 100.0, -4000.0, -100.0)] {
        vertices.extend([[300.0, y0, z0], [300.0, y1, z0], [300.0, y1, z1], [300.0, y0, z0], [300.0, y1, z1], [300.0, y0, z1]]);
    }
    let cells = cells_of(&vertices, 0.0);
    assert_eq!(cells.lamps.of(cell_at(&cells, [800.0, 10.0, 10.0])), [0]);
    assert!(cells.lamps.of(cell_at(&cells, [800.0, 600.0, 10.0])).is_empty());
}

#[test]
fn a_joined_lamp_follows_its_owners_cube_and_lights_past_its_reach() {
    let vertices = wall(20.0);
    let casters: Vec<u32> = (0..vertices.len() as u32).collect();
    let joined = CellLamp::of(&LampRecord { position: Vec3::X * 40.0, radius: 1000.0, color: Vec3::ONE, ..LampRecord::default() }, 16, None);
    let cells = lamp_cells(&vertices, &[owner_at(Vec3::ZERO, 12.0, &casters), joined], 128.0, None);
    assert_eq!(cells.lamps.of(cell_at(&cells, [-500.0, 10.0, 10.0])), [0, 1]);
    assert!(cells.lamps.of(cell_at(&cells, [900.0, 10.0, 10.0])).is_empty());
    assert_eq!(cells.lamps.of(cell_at(&cells, [1010.0, 10.0, 10.0])), [1]);
}

#[test]
fn the_pair_budget_counts_the_pairs_left_after_the_cull() {
    let wide = |count: u32| (0..count).map(|lamp| open_lamp([0.0; 3], 4000.0, lamp)).collect::<Vec<_>>();
    let cells = lamp_cells(&[], &wide(40), 128.0, None);
    assert!(40 * u64::from(cells.dims.iter().product::<u32>()) > MOST_PAIRS, "forty lamps' bounding cubes hold more pairs than the budget");
    assert_eq!(cells.cell, 128.0);
    assert_eq!(lamp_cells(&[], &wide(80), 128.0, None).cell, 256.0);
}

#[test]
fn cells_tried_eight_at_a_time_come_out_as_each_tried_alone() {
    let vertices = wall(300.0);
    let casters: Vec<u32> = (0..vertices.len() as u32).collect();
    let lamp = owner_at(Vec3::new(37.0, -11.0, 5.0), 12.0, &casters);
    let cells = lamp_cells(&vertices, std::slice::from_ref(&lamp), 128.0, None);
    let cube = Cube::drawn(&lamp, &vertices);
    let mut alone = Vec::new();
    for z in 0..cells.dims[2] {
        for y in 0..cells.dims[1] {
            for x in 0..cells.dims[0] {
                let corner = std::array::from_fn(|axis| cells.origin[axis] + [x, y, z][axis] as f32 * cells.cell - lamp.position[axis]);
                let (low, high) = cell_box(corner, cells.cell);
                if matches!(box_reach(&lamp, cube.as_ref(), low, high), Reach::Lit(_)) {
                    alone.push(cells.index([x, y, z]));
                }
            }
        }
    }
    let listed: Vec<usize> = (0..cells.lamps.starts.len() - 1).filter(|&cell| !cells.lamps.of(cell).is_empty()).collect();
    assert!(alone.len() > 100 && alone.len() < cells.lamps.starts.len() - 100, "{}", alone.len());
    assert_eq!(listed, alone);
}

fn shader_share(record: &LampRecord, point: Vec3) -> f32 {
    let to_light = record.position - point;
    let x2 = to_light.length_squared() / (record.radius * record.radius);
    if x2 >= 1.0 {
        return 0.0;
    }
    let mut cone = 1.0;
    if record.spot_scale > 0.0 {
        let share = ((-record.spot_axis).dot(to_light / to_light.length().max(0.01)) * record.spot_scale + record.spot_offset).clamp(0.0, 1.0);
        cone = share * share;
    }
    let shown = record.color.map(f32::sqrt) * ((1.0 - x2 * (3.0 - 2.0 * x2.sqrt())) * cone);
    shown.dot(LUMINANCE)
}

const LAMP_AT: Vec3 = Vec3::new(30.0, -20.0, 10.0);

fn spot_record(along: Vec3, sine: f32, color: f32) -> LampRecord {
    let scale = 1.0 / (1.0 - sine);
    LampRecord { position: LAMP_AT, radius: 1000.0, color: Vec3::splat(color), spot_axis: along, spot_scale: scale, spot_offset: -sine * scale, ..LampRecord::default() }
}

#[test]
fn a_cell_loses_only_a_lamp_the_shader_would_skip_at_every_point_of_it() {
    let point_lamp = LampRecord { position: LAMP_AT, radius: 1000.0, color: Vec3::splat(0.05), ..LampRecord::default() };
    let down = spot_record(Vec3::new(0.2, -0.9, -0.38).normalize(), 0.5, 0.6);
    let narrow = spot_record(Vec3::new(-0.7, 0.1, 0.7).normalize(), 0.875, 1.0);
    for (record, most_listed) in [(point_lamp, 1.0), (down, 0.45), (narrow, 0.2)] {
        let lamp = CellLamp::of(&record, 0, None);
        let cells = lamp_cells(&[], std::slice::from_ref(&lamp), 128.0, None);
        let (mut listed, mut dropped) = (0, 0);
        for index in 0..cells.lamps.starts.len() - 1 {
            let at = [index as u32 % cells.dims[0], index as u32 / cells.dims[0] % cells.dims[1], index as u32 / (cells.dims[0] * cells.dims[1])];
            let corner = Vec3::from(std::array::from_fn(|axis| cells.origin[axis] + at[axis] as f32 * cells.cell));
            if !cells.lamps.of(index).is_empty() {
                listed += 1;
                continue;
            }
            dropped += 1;
            for step in 0..125u32 {
                let inside = Vec3::new((step % 5) as f32, (step / 5 % 5) as f32, (step / 25) as f32) * (cells.cell / 4.0);
                let share = shader_share(&record, corner + inside);
                assert!(share < LAMP_SMALLEST, "cell {at:?} lost a lamp that gives {share} at {inside}");
            }
        }
        let share = listed as f32 / (listed + dropped) as f32;
        assert!(listed > 20 && share <= most_listed, "{listed} of {} cells listed", listed + dropped);
    }
}

#[test]
fn a_lamp_without_a_tile_lights_through_walls() {
    let cells = lamp_cells(&wall(300.0), &[open_lamp([0.0; 3], 1000.0, 0)], 128.0, None);
    assert_eq!(cells.lamps.of(cell_at(&cells, [900.0, 10.0, 10.0])), [0]);
}

#[test]
fn the_cube_holds_the_distance_to_a_wall_over_the_reach() {
    let vertices = wall(300.0);
    let casters: Vec<u32> = (0..6).collect();
    let cube = Cube::drawn(&owner_at(Vec3::ZERO, 0.0, &casters), &vertices).unwrap();
    let middle = cube.levels[0][32 * 64 + 32];
    assert!((middle - 0.3).abs() < 0.01, "{middle}");
    assert!(cube.levels[0][64 * 64..2 * 64 * 64].iter().all(|&texel| texel == 1.0));
    assert_eq!(cube.levels.len(), 7);
}

#[test]
fn a_grid_too_large_takes_larger_cells() {
    let cells = grid(&[open_lamp([0.0; 3], 1000.0, 0), open_lamp([200_000.0, 0.0, 0.0], 1000.0, 0)], None, 128.0);
    assert_eq!(cells.cell, 256.0);
    assert!(cells.dims[0] <= MOST_CELLS_AN_AXIS);
}

#[test]
fn a_cube_is_as_wide_as_the_unshrunk_plain_face_was() {
    let faces = |unit: u32| [100.0, 500.0, 5000.0].map(|shadow_reach| CellLamp::of(&LampRecord { shadow_reach, ..LampRecord::default() }, unit, Some(&[])).shadow.map(|shadow| shadow.side));
    assert_eq!(faces(32), [Some(64), Some(128), Some(256)]);
    assert_eq!(faces(64), [Some(128), Some(256), Some(512)]);
    assert!(CellLamp::of(&LampRecord::default(), 64, None).shadow.is_none());
}

#[test]
fn a_far_reaching_lamp_keeps_the_grid_within_the_level() {
    let cells = grid(&[open_lamp([0.0; 3], 200_000.0, 0)], Some(level_bounds(&[[-1000.0, -500.0, 0.0], [1000.0, 500.0, 300.0]], &[])), 128.0);
    assert_eq!(cells.cell, 128.0);
    assert_eq!(cells.origin, [-1128.0, -628.0, -128.0]);
    assert_eq!(cells.dims, [18, 10, 5]);
}

#[test]
fn the_grid_starts_at_the_lowest_reach_of_its_lamps() {
    let cells = grid(&[open_lamp([0.0, 50.0, -10.0], 100.0, 0), open_lamp([300.0, 0.0, 0.0], 20.0, 0)], None, 128.0);
    assert_eq!(cells.origin, [-100.0, -50.0, -110.0]);
    assert_eq!(cells.dims, [4, 2, 2]);
}

#[test]
fn the_book_points_each_lit_cell_at_its_lamps() {
    let cells = LampCells { origin: [1.0, 2.0, 3.0], cell: 128.0, dims: [2, 1, 1], lamps: Buckets { starts: vec![0, 0, 5], items: vec![0, 1, 1, 0, 1] }, in_reach: 5 };
    let records = [LampRecord { radius: 7.0, ..LampRecord::default() }, LampRecord { radius: 9.0, ..LampRecord::default() }];
    let book = book_data(&cells, &records, &[], &[vec![2], Vec::new()], &[]);
    let header = BookHeader { grid_origin: Vec3::new(1.0, 2.0, 3.0), cell: 128.0, grid_sides: UVec3::new(2, 1, 1), lamp_count: 2, ..BookHeader::default() };
    assert_eq!(book.header, header);
    assert_eq!(book.records, records);
    assert_eq!(book.zone_masks, [[0b101, 0, 0, 0, 0, 0, 0, 0], [u32::MAX; 8]]);
    let block = 1 + 2 * BLOCK_CELLS as usize;
    assert_eq!((book.lists.len(), &book.lists[..5], &book.lists[block..]), (block + 5, &[1, 0, 0, block as u32, 5][..], &[0, 1, 1, 0, 1][..]));
    assert!(book.lists[5..block].iter().all(|&word| word == 0));
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_book.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "CELL_BLOCK"), f64::from(CELL_BLOCK));
}

#[test]
fn the_book_holds_a_zone_word_a_patch_between_the_surfaces_and_the_cells() {
    let cells = LampCells { dims: [1, 1, 1], lamps: Buckets { starts: vec![0, 1], items: vec![0] }, ..LampCells::default() };
    let book = book_data(&cells, &[LampRecord::default()], &[[0, 2, 0]], &[Vec::new()], &[[0, 0], [3, 7]]);
    assert_eq!((book.header.surfaces_start, book.header.patches_start, book.header.cells_start), (0, 3, 5));
    let block = 6 + 2 * BLOCK_CELLS as usize;
    assert_eq!((book.lists.len(), &book.lists[..8], book.lists[block]), (block + 1, &[0, 2, 0, 0, 3 | 7 << 8, 6, block as u32, 1][..], 0));
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_cache.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "PATCH_BACK_ZONE_SHIFT"), f64::from(PATCH_BACK_ZONE_SHIFT));
}
