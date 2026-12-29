use super::*;
use crate::effects::decal_tag::{DRY_SHIFT, FADE_SHIFT};
use crate::gpu::shaders::shader_const;

const TICK: f32 = 0.1;

fn mover(key: u64, body: u64, part: MoverPart, x: f32, y: f32, z: f32) -> LiquidMover {
    LiquidMover { key, body, at: Vector::new(x, y, z), radius: 3.0, seen: true, part }
}

const LEVEL_FLOOR: fn(Vector, f32) -> Option<f32> = |_, _| Some(0.0);

fn loaded(keys: &[u64], volume: f32) -> Prints {
    let mut prints = Prints::default();
    for &key in keys {
        prints.loads.insert(key, Load { volume, kind: 3.0, seen: 0.0 });
    }
    prints
}

fn plant(prints: &mut Prints, foot_z: f32, pelvis_z: f32, floor: impl Fn(Vector, f32) -> Option<f32>) -> Vec<Mark> {
    let foot = mover(11, 1, MoverPart::Foot(Side::Right), 0.0, 5.0, foot_z);
    assert!(prints.step(&[mover(10, 1, MoverPart::Pelvis, 0.0, 0.0, pelvis_z), foot], TICK, &floor).is_empty());
    prints.step(&[mover(10, 1, MoverPart::Pelvis, 5.0, 0.0, pelvis_z), foot], 2.0 * TICK, &floor)
}

struct Ground(f32);

impl Floor for Ground {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        (from.z >= self.0 && from.z - reach <= self.0).then_some(self.0)
    }

    fn clear(&self, _from: Vector, _to: Vector) -> bool {
        true
    }
}

#[test]
fn a_planted_foot_prints_a_quarter_of_its_load() {
    let mut prints = loaded(&[11], 8.0);
    let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
    assert_eq!(marks.len(), 1);
    assert_eq!((marks[0].volume, marks[0].at.z, marks[0].size), (2.0, 0.0, PRINT_SIZE));
    assert_eq!(marks[0].tag & (PRINT_SMEAR | PRINT_LEFT), 0);
    assert_eq!(prints.loads[&11].volume, 6.0);
}

#[test]
fn a_print_too_thin_to_show_is_not_made() {
    let mut prints = loaded(&[11], 1.0);
    assert!(plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR).is_empty());
    assert_eq!(prints.loads[&11].volume, 1.0);
}

#[test]
fn a_print_takes_no_more_than_it_shows_and_the_load_keeps_the_rest() {
    let mut prints = loaded(&[11], 100.0);
    let shows = FULL_DEPTH * (PRINT_SIZE[0] * PRINT_SIZE[1] * SOLE_SHARE);
    let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
    assert_eq!((marks.len(), marks[0].volume, marks[0].tag >> WET_SHIFT & 0xf), (1, shows, 15));
    assert_eq!(prints.loads[&11].volume, 100.0 - shows);
}

#[test]
fn a_foot_ten_units_above_the_floor_still_prints() {
    let mut prints = loaded(&[11], 8.0);
    let marks = plant(&mut prints, 10.0, 40.0, LEVEL_FLOOR);
    assert_eq!((marks.len(), marks[0].at.z), (1, 0.0));
}

#[test]
fn a_corpses_feet_print_nothing() {
    let mut prints = loaded(&[11], 8.0);
    assert!(plant(&mut prints, 2.0, 5.0, LEVEL_FLOOR).is_empty());
    assert_eq!(prints.loads[&11].volume, 8.0);
}

#[test]
fn a_floor_beyond_the_layer_is_found_by_a_trace() {
    let mut prints = loaded(&[11], 8.0);
    let marks = plant(&mut prints, 2.0, 40.0, floor_or_trace(|_, _| None, Some(&Ground(-1.0))));
    assert_eq!((marks.len(), marks[0].at.z), (1, -1.0));
}

#[test]
fn only_blood_loads_a_part() {
    let mut prints = Prints::default();
    let foot = [mover(11, 1, MoverPart::Foot(Side::Right), 0.0, 5.0, 2.0)];
    prints.take(&[(0, 8.0, 3.0), (0, 2.0, 4.0), (0, 5.0, 2.0)], [(0, 11)].into_iter(), &foot, 0.0);
    assert_eq!(prints.loads[&11], Load { volume: 8.0, kind: 3.0, seen: 0.0 });
    let marks = plant(&mut prints, 2.0, 40.0, LEVEL_FLOOR);
    assert_eq!((marks.len(), marks[0].volume), (1, 2.0));
}

#[test]
fn a_load_holds_no_more_than_its_part_carries() {
    let mut prints = Prints::default();
    let movers = [mover(11, 1, MoverPart::Foot(Side::Left), 0.0, 0.0, 2.0), mover(12, 1, MoverPart::Torso, 0.0, 0.0, 6.0)];
    for _ in 0..2 {
        prints.take(&[(0, 50.0, 3.0), (1, 100.0, 3.0)], [(0, 11), (1, 12)].into_iter(), &movers, 0.0);
    }
    assert_eq!((prints.loads[&11].volume, prints.loads[&12].volume), (FOOT_LOAD, BODY_LOAD));
}

#[test]
fn a_dragged_corpse_smears_once_per_segment_from_its_pelvis() {
    let parts = [(50, MoverPart::Pelvis, 9.0), (51, MoverPart::Torso, 8.0), (52, MoverPart::Limb, 5.0), (53, MoverPart::Foot(Side::Left), 4.0)];
    let mut prints = loaded(&[50, 51, 52, 53], 100.0);
    let mut marks = Vec::new();
    for i in 0..30 {
        let movers = parts.map(|(key, part, radius)| LiquidMover { radius, ..mover(key, 5, part, 2.0 * i as f32, 0.0, 4.0) });
        let laid = prints.step(&movers, TICK * (i + 1) as f32, LEVEL_FLOOR);
        assert!(laid.len() <= 1);
        marks.extend(laid);
    }
    assert!(marks.len() >= 3);
    assert!(marks.iter().all(|mark| mark.tag & PRINT_SMEAR != 0 && mark.size[0] == 18.0));
    assert_eq!([51, 52, 53].map(|key| prints.loads[&key].volume), [100.0; 3]);
}

#[test]
fn steps_alternate_and_face_along_the_stride() {
    let mut prints = loaded(&[11, 12], 1000.0);
    let foot_x = |i: u32, phase: u32| 40.0 * ((i + phase) / 4) as f32 + [0.0, 0.0, 20.0, 40.0][((i + phase) % 4) as usize];
    let mut lefts = Vec::new();
    for i in 0..17 {
        let movers = [
            mover(10, 1, MoverPart::Pelvis, 10.0 * i as f32, 0.0, 40.0),
            mover(11, 1, MoverPart::Foot(Side::Left), foot_x(i, 0), -5.0, 2.0),
            mover(12, 1, MoverPart::Foot(Side::Right), foot_x(i, 2), 5.0, 2.0),
        ];
        for mark in prints.step(&movers, TICK * (i + 1) as f32, LEVEL_FLOOR) {
            assert!((mark.way[0] - 1.0).abs() < 1e-5 && mark.way[1].abs() < 1e-5);
            lefts.push(mark.tag & PRINT_LEFT != 0);
        }
    }
    assert!(lefts.len() >= 6);
    assert!(lefts.windows(2).all(|pair| pair[0] != pair[1]));
}

#[test]
fn a_hidden_body_steps_every_stride_on_alternate_sides() {
    let mut prints = loaded(&[20], 1000.0);
    let mut marks = Vec::new();
    for i in 0..17 {
        let pelvis = LiquidMover { seen: false, ..mover(20, 2, MoverPart::Pelvis, 15.0 * i as f32, 0.0, 40.0) };
        marks.extend(prints.step(&[pelvis], TICK * (i + 1) as f32, LEVEL_FLOOR));
    }
    assert_eq!(marks.iter().map(|mark| mark.at.x).collect::<Vec<_>>(), [1.0, 2.0, 3.0, 4.0].map(|n| n * HIDDEN_STEP));
    assert_eq!(marks.iter().map(|mark| mark.at.y).collect::<Vec<_>>(), [1.0, -1.0, 1.0, -1.0].map(|side| side * HIDDEN_SIDE));
    assert_eq!(marks.iter().map(|mark| mark.tag & PRINT_LEFT != 0).collect::<Vec<_>>(), [false, true, false, true]);
    assert!(marks.iter().all(|mark| mark.at.z == 0.0 && mark.way == [1.0, 0.0]));
}

#[test]
fn the_player_steps_on_the_view_bobs_lows_on_the_foot_it_sways_over() {
    let mut prints = loaded(&[20], 1000.0);
    let mut marks = Vec::new();
    let low = |n: f32| (0.75 + n) * TAU / 16.0;
    for i in 0..40 {
        prints.bob = Some((2, low(0.0) - 0.05 + 0.1 * i as f32 * TAU / 16.0));
        let pelvis = LiquidMover { seen: false, ..mover(20, 2, MoverPart::Pelvis, 3.0 * i as f32, 0.0, 40.0) };
        marks.extend(prints.step(&[pelvis], TICK * (i + 1) as f32, LEVEL_FLOOR));
    }
    assert_eq!(marks.len(), 4, "a low every ten ticks: {marks:?}");
    assert_eq!(marks.iter().map(|mark| mark.tag & PRINT_LEFT != 0).collect::<Vec<_>>(), [false, true, false, true]);
    assert!(marks.windows(2).all(|pair| (pair[1].at.x - pair[0].at.x - 30.0).abs() < 1e-3));
}

#[test]
fn a_wet_part_leaves_one_compact_contact_mark_before_sliding() {
    let mut prints = loaded(&[30], 10.0);
    let piece = |z| LiquidMover { radius: 4.0, ..mover(30, 30, MoverPart::Detached, 0.0, 0.0, z) };
    assert!(prints.step(&[piece(24.0)], TICK, LEVEL_FLOOR).is_empty());
    let marks = prints.step(&[piece(3.0)], 2.0 * TICK, LEVEL_FLOOR);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].size[0], marks[0].size[1]);
    assert_eq!(marks[0].volume + prints.loads[&30].volume, 10.0);
    assert!(prints.step(&[piece(3.0)], 3.0 * TICK, LEVEL_FLOOR).is_empty());
}

#[test]
fn detached_parts_need_wet_contact_and_do_not_bridge_a_step() {
    let mut wet = loaded(&[30], 4.0);
    let mut dry = Prints::default();
    for (i, z) in [0.0, 0.0, 10.0, 10.0].into_iter().enumerate() {
        let piece = LiquidMover { radius: 4.0, ..mover(30, 30, MoverPart::Detached, 7.0 * i as f32, 0.0, z + 3.0) };
        let now = TICK * (i + 1) as f32;
        assert!(dry.step(&[piece], now, |_, _| Some(z)).is_empty());
        let marks = wet.step(&[piece], now, |_, _| Some(z));
        assert_eq!(marks.len(), i % 2);
        if let Some(mark) = marks.first() {
            assert_eq!(mark.way, [1.0, 0.0]);
        }
    }
}

#[test]
fn a_dragged_bloody_torso_lays_tapering_segments() {
    let mut prints = loaded(&[30], 40.0);
    let mut marks = Vec::new();
    for i in 0..60 {
        let torso = LiquidMover { radius: 6.0, ..mover(30, 3, MoverPart::Torso, 2.0 * i as f32, 0.0, 3.0) };
        marks.extend(prints.step(&[torso], TICK * (i + 1) as f32, LEVEL_FLOOR));
    }
    assert!(marks.len() >= 6);
    let wet = |mark: &Mark, shift: u32| mark.tag >> shift & 0xf;
    for mark in &marks {
        assert!(mark.tag & PRINT_SMEAR != 0 && mark.size[0] == 12.0);
        let length = mark.size[1] - mark.size[0];
        assert!((SMEAR_SPACING[0]..SMEAR_SPACING[1] + 2.0).contains(&length), "{length}");
    }
    assert!(marks.windows(2).all(|pair| wet(&pair[1], WET_SHIFT) == wet(&pair[0], END_WET_SHIFT)));
    assert!(wet(&marks[marks.len() - 1], END_WET_SHIFT) < wet(&marks[0], END_WET_SHIFT));
    let laid: f32 = marks.iter().map(|mark| mark.volume).sum();
    assert!((prints.loads[&30].volume + laid - 40.0).abs() < 1e-3);
}

#[test]
fn the_oldest_prints_and_smears_give_way() {
    let mut prints = Prints::default();
    let prints_out = (0..130).filter(|_| prints.lay(PRINT_TAG, Entity::PLACEHOLDER).is_some()).count();
    let smears_out = (0..136).filter(|_| prints.lay(PRINT_TAG | PRINT_SMEAR, Entity::PLACEHOLDER).is_some()).count();
    assert_eq!((prints.prints.len(), prints.smears.len(), prints_out, smears_out), (MOST_PRINTS, MOST_SMEARS, 2, 8));
}

#[test]
fn loads_grow_from_what_each_carrier_took() {
    let mut prints = Prints::default();
    let taken = [(2, 1.5, 3.0), (5, 0.5, 4.6), (9, 4.0, 3.0)];
    prints.take(&taken, [(2, 100), (5, 101)].into_iter(), &[], 0.0);
    prints.take(&taken[..1], [(2, 100)].into_iter(), &[], 0.0);
    assert_eq!(prints.loads.len(), 2);
    assert_eq!((prints.loads[&100].volume, prints.loads[&100].kind), (3.0, 3.0));
    assert_eq!((prints.loads[&101].volume, prints.loads[&101].kind), (0.5, 4.6));
}

#[test]
fn a_load_outlasts_its_part_by_ten_seconds() {
    let mut prints = loaded(&[40], 5.0);
    prints.step(&[mover(40, 4, MoverPart::Limb, 0.0, 0.0, 50.0)], 1.0, LEVEL_FLOOR);
    prints.step(&[], 1.0 + LOAD_KEPT - 0.5, LEVEL_FLOOR);
    assert!(prints.loads.contains_key(&40));
    prints.step(&[], 1.0 + LOAD_KEPT + 0.5, LEVEL_FLOOR);
    assert!(!prints.loads.contains_key(&40));
}

#[test]
fn the_shader_reads_a_prints_tag_as_it_is_written() {
    let shader = crate::gpu::shaders::DECAL_SHADERS;
    let bits = |name: &str| shader_const(shader, name) as u32;
    let names = ["PRINT_LEFT", "PRINT_SMEAR", "PRINT_WET_SHIFT", "PRINT_END_SHIFT", "DRY_SHIFT", "FADE_SHIFT"];
    assert_eq!(names.map(bits), [PRINT_LEFT, PRINT_SMEAR, WET_SHIFT, END_WET_SHIFT, DRY_SHIFT, FADE_SHIFT]);
    assert_eq!(PRINT_TAG & bits("TARGET_ACTOR"), 0);
    assert_eq!(PRINT_TAG & (bits("WOUND") | bits("ALPHA_TEST") | 0x7), 0);
    let dome = ["PRINT_DRIEST", "PRINT_WETTEST"].map(|name| shader_const(shader, name) as f32);
    assert!(dome[0] > 0.5 && dome[0] < dome[1] && dome[1] <= 1.0, "a print's rim stays inside its outline: {dome:?}");
}

#[test]
fn a_print_dries_and_fades_by_steps() {
    let tag = PRINT_TAG | 9 << WET_SHIFT;
    assert_eq!(aged_tag(tag, 30.0, 0.0, Some(0.0)), tag);
    assert_eq!(aged_tag(tag, 3600.0, 100.0, Some(100.0)), tag | 15 << DRY_SHIFT);
    assert_eq!(aged_tag(tag, 30.0, 30.0, Some(30.0)) >> FADE_SHIFT & 0x1f, 31);
}

#[test]
fn a_print_lies_on_the_floor_along_its_way() {
    let mark = Mark { at: Vector::new(1.0, 2.0, 3.0), way: [1.0, 0.0], size: PRINT_SIZE, tag: PRINT_TAG, volume: 1.0 };
    let transform = mark_transform(&mark, Vec3::new(10.0, 20.0, 30.0));
    assert_eq!(transform.translation, Vec3::new(11.0, 23.0, 32.0));
    assert!((transform.rotation * Vec3::Y).abs_diff_eq(Vec3::X, 1e-5));
    assert!((transform.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-5));
    assert_eq!(transform.scale, Vec3::new(PRINT_SIZE[0], PRINT_SIZE[1], DECAL_DEPTH));
}
