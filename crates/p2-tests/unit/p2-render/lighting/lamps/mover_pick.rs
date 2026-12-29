use super::*;
use super::super::atlas::lamp_bake;
use super::super::book::{BookHeader, LampRecord};
use super::super::cells::{CellLamp, book_data, lamp_cells};
use bevy::math::{Quat, UVec3, Vec3A};

#[test]
fn the_sections_of_one_model_share_its_joints() {
    use bevy::ecs::{system::RunSystemOnce, world::World};
    let mut world = World::new();
    let joints = vec![world.spawn(GlobalTransform::from_xyz(1.0, 0.0, 0.0)).id(), world.spawn(GlobalTransform::IDENTITY).id()];
    let mut bindposes = Assets::<SkinnedMeshInverseBindposes>::default();
    let skin = SkinnedMesh { inverse_bindposes: bindposes.add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2])), joints };
    world.insert_resource(bindposes);
    let built = world.run_system_once(move |bindposes: Res<Assets<SkinnedMeshInverseBindposes>>, joints: Query<Ref<GlobalTransform>>| {
        let (mut skins, mut into) = (Skins::default(), Vec::new());
        let sections = [(); 2].map(|()| skin_joints(&skin, &bindposes, &joints, &mut skins, &mut into));
        (sections, into)
    });
    let ([body, legs], matrices) = built.expect("system runs");
    assert_eq!((body, legs), (Some(0..2), Some(0..2)));
    assert_eq!(matrices, [Mat4::from_translation(Vec3::X), Mat4::IDENTITY]);
}

fn listing(lamps: &[u32], owner: impl Fn(u32) -> u32) -> LampBake {
    let header = BookHeader { grid_origin: Vec3::splat(-1e5), cell: 2e5, grid_sides: UVec3::ONE, ..BookHeader::default() };
    let records: Vec<LampRecord> = (0..=lamps.iter().copied().max().unwrap_or(0)).map(|lamp| LampRecord { shadow_owner: owner(lamp), ..LampRecord::default() }).collect();
    let mut bake = lamp_bake(&[], 0, &[], &[]);
    let mut cells = vec![0; 129];
    cells[..3].copy_from_slice(&[1, 129, lamps.len() as u32]);
    cells.extend_from_slice(lamps);
    bake.keep_book(header, &records, &cells);
    bake
}

fn baked(lamps: &[(Vec3, f32)], walls: &[[f32; 3]]) -> LampBake {
    let records: Vec<LampRecord> = (0u32..).zip(lamps).map(|(lamp, &(position, radius))| LampRecord { position, radius, color: Vec3::ONE, shadow_reach: radius, shadow_owner: lamp, ..LampRecord::default() }).collect();
    let casters: Vec<u32> = (0..walls.len() as u32).collect();
    let cell_lamps: Vec<CellLamp> = records.iter().map(|record| CellLamp::of(record, 16, Some(&casters))).collect();
    let data = book_data(&lamp_cells(walls, &cell_lamps, 128.0, None), &records, &[], &vec![Vec::new(); records.len()], &[]);
    let mut bake = lamp_bake(&[], 0, &[], &[]);
    bake.keep_book(data.header, &records, &data.lists[data.header.cells_start as usize..]);
    bake
}

#[test]
fn a_box_takes_the_lamp_that_lights_it_most_and_not_a_spot_turned_away() {
    let bake = baked(&[(Vec3::ZERO, 500.0), (Vec3::new(100.0, 0.0, 0.0), 500.0)], &[]);
    let lamp = |lamp: u32, at: Vec3, spot: Option<(Vec3, f32)>, strength: f32| Lit { lamp, at, falloff: LampFalloff { range: 500.0, spot }, strength, score: 0.0 };
    let (low, high) = (Vec3::new(40.0, -10.0, -10.0), Vec3::new(60.0, 10.0, 10.0));
    let turned_away = [lamp(0, Vec3::ZERO, None, 1.0), lamp(1, Vec3::new(100.0, 0.0, 0.0), Some((Vec3::X, 0.5)), 4.0)];
    assert_eq!(strongest_lamp(&bake, &turned_away, low, high), Some(0));
    let facing = [turned_away[0], lamp(1, Vec3::new(100.0, 0.0, 0.0), Some((Vec3::NEG_X, 0.5)), 4.0)];
    assert_eq!(strongest_lamp(&bake, &facing, low, high), Some(1));
    assert_eq!(strongest_lamp(&bake, &[], low, high), None);
}
#[test]
fn a_mover_scores_its_lamps_again_only_when_it_moves_or_the_lamps_change() {
    let brute = |lamps: &[Lit], middle: Vec3| {
        let mut scored: Vec<Lit> = lamps.iter().filter_map(|lamp| {
            let score = lamp_score(lamp, middle - Vec3::splat(20.0), middle + Vec3::splat(20.0));
            (score > 0.0).then_some(Lit { score, ..*lamp })
        }).collect();
        scored.sort_unstable_by(by_score);
        scored
    };
    let lamps = (0..6).map(|number| Lit { lamp: number, at: Vec3::new(number as f32 * 300.0, 100.0, 0.0), falloff: LampFalloff { range: 900.0, spot: None }, strength: 1.0, score: 0.0 }).collect();
    let mut state = PickState { lamps, shown: vec![true; 6], ..PickState::default() };
    let bake = listing(&[0, 1, 2, 3, 4, 5], |lamp| lamp);
    let (still, moving) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
    let place = |state: &mut PickState, mover: Entity, at: Vec3| {
        state.bounds.insert(mover, MoverBox { bounds: Bounds { min: (at - Vec3::splat(20.0)).to_array().into(), max: (at + Vec3::splat(20.0)).to_array().into() } });
    };
    place(&mut state, still, Vec3::new(100.0, 0.0, 0.0));
    place(&mut state, moving, Vec3::new(1200.0, 0.0, 0.0));
    let all = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None };
    state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
    let made = |state: &PickState, mover: Entity| state.movers[&mover].scored_for;
    let still_made = made(&state, still);
    place(&mut state, moving, Vec3::new(400.0, 0.0, 0.0));
    state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
    assert_eq!(made(&state, still), still_made);
    let held = |state: &PickState, mover: Entity| state.movers[&mover].scored.iter().map(|&(_, lit)| lit).collect::<Vec<Lit>>();
    assert_eq!(held(&state, moving), brute(&state.lamps, Vec3::new(400.0, 0.0, 0.0)));
    state.lamps.truncate(2);
    state.lamps_made += 1;
    state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
    assert_ne!(made(&state, still), still_made);
    for (mover, middle) in [(still, Vec3::new(100.0, 0.0, 0.0)), (moving, Vec3::new(400.0, 0.0, 0.0))] {
        assert_eq!(held(&state, mover), brute(&state.lamps, middle));
    }
}

#[test]
fn a_mover_box_kept_across_frames_matches_one_made_from_scratch() {
    let id = |number| Entity::from_raw_u32(number).unwrap();
    let (one, two) = (id(100), id(101));
    let all: Vec<Entity> = (1..=8).map(id).collect();
    let boxed = |root, at: f32| (root, Vec3::splat(at), Vec3::splat(at + 10.0));
    let mut meshes: FxHashMap<Entity, (Entity, Vec3, Vec3)> = [(id(1), boxed(one, 1.0)), (id(2), boxed(one, 5.0)), (id(3), boxed(two, -40.0)), (id(4), boxed(two, 30.0))].into_iter().collect();
    let scratch = |meshes: &FxHashMap<Entity, (Entity, Vec3, Vec3)>| {
        let mut fresh = PickState::default();
        fresh.recheck.extend(&all);
        fresh.recast(|entity| meshes.get(&entity).copied());
        fresh.bounds
    };
    let same = |kept: &FxHashMap<Entity, MoverBox>, fresh: &FxHashMap<Entity, MoverBox>| {
        kept.len() == fresh.len() && kept.iter().all(|(root, a)| fresh.get(root).is_some_and(|b| a.bounds == b.bounds))
    };
    let mut state = PickState::default();
    state.recheck.extend(&all);
    state.recast(|entity| meshes.get(&entity).copied());
    assert!(same(&state.bounds, &scratch(&meshes)));
    let steps = [
        (id(1), Some(boxed(one, -90.0))),
        (id(3), Some(boxed(one, 200.0))),
        (id(4), None),
        (id(6), Some(boxed(id(102), 7.0))),
    ];
    for (entity, now) in steps {
        match now {
            Some(now) => meshes.insert(entity, now),
            None => meshes.remove(&entity),
        };
        state.recheck.push(entity);
        state.recast(|entity| meshes.get(&entity).copied());
        assert!(same(&state.bounds, &scratch(&meshes)), "after {entity:?}");
    }
    assert!(!state.bounds.contains_key(&two) && !state.members.contains_key(&two));
    let three = id(103);
    let hidden = boxed(three, 50.0);
    meshes.extend([(id(7), hidden), (id(8), boxed(three, 60.0))]);
    state.recheck.extend([id(7), id(8)]);
    state.recast(|entity| meshes.get(&entity).copied());
    meshes.remove(&id(7));
    meshes.remove(&id(8));
    state.recheck.push(id(8));
    state.recast(|entity| meshes.get(&entity).copied());
    meshes.insert(id(7), hidden);
    state.recheck.push(id(7));
    state.recast(|entity| meshes.get(&entity).copied());
    assert!(same(&state.bounds, &scratch(&meshes)), "a mover whose box left with its last member gets it back");
}

#[test]
fn a_turned_and_scaled_box_is_held_by_its_world_box() {
    let aabb = Aabb { center: Vec3A::new(0.0, 1.0, 0.0), half_extents: Vec3A::new(1.0, 1.0, 2.0) };
    let placed = GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)).with_scale(Vec3::splat(2.0)));
    let (min, max) = world_min_max(&aabb, &placed);
    assert!(min.abs_diff_eq(Vec3::new(6.0, 0.0, -2.0), 1e-4) && max.abs_diff_eq(Vec3::new(14.0, 4.0, 2.0), 1e-4), "{min} {max}");
}

fn lit_from(at: Vec3, range: f32) -> (u32, Lit) {
    (0, Lit { lamp: 0, at, falloff: LampFalloff { range, spot: None }, strength: 1.0, score: 1.0 })
}

fn mover_at(at: Vec3) -> MoverBox {
    MoverBox { bounds: Bounds { min: (at - Vec3::splat(10.0)).to_array().into(), max: (at + Vec3::splat(10.0)).to_array().into() } }
}

#[test]
fn a_shadow_box_reaches_from_the_mover_away_from_its_lamp() {
    let (low, high) = shadow_box(Vec3::splat(-10.0), Vec3::splat(10.0), [(Vec3::new(0.0, 100.0, 0.0), 300.0)].into_iter());
    assert!(low.y < -150.0 && high.y >= 10.0, "{low} {high}");
    assert!(high.y < 100.0);
    let (low, high) = shadow_box(Vec3::splat(-10.0), Vec3::splat(10.0), [(Vec3::ZERO, 300.0)].into_iter());
    assert_eq!((low, high), (Vec3::splat(-300.0), Vec3::splat(300.0)));
}

#[test]
fn a_mover_out_of_view_is_kept_while_its_shadow_falls_in_view() {
    let eye = Transform::from_xyz(0.0, 0.0, 500.0);
    let lens = Projection::Perspective(bevy::camera::PerspectiveProjection { fov: std::f32::consts::FRAC_PI_2, aspect_ratio: 1.0, ..Default::default() });
    let sight = Sight::new(Some((&eye, &lens)), None, None, None, None);
    let box_at = mover_at(Vec3::new(700.0, 0.0, 0.0));
    let mut toward_view = MoverState { scored: vec![lit_from(Vec3::new(1000.0, 0.0, 0.0), 2000.0)], ..MoverState::default() };
    assert!(toward_view.in_sight(&box_at, 0, &sight, 1.0));
    let mut away = MoverState { scored: vec![lit_from(Vec3::ZERO, 1000.0)], ..MoverState::default() };
    assert!(away.in_sight(&box_at, 0, &sight, 0.1));
    assert!(!away.in_sight(&box_at, 0, &sight, SIGHT_HOLD_SECONDS));
    let sunlit = Sight::new(Some((&eye, &lens)), None, None, None, Some(Vec3::new(1.0, 1.0, 0.0).normalize()));
    let mut unlit = MoverState::default();
    assert!(!unlit.in_sight(&box_at, 0, &sight, SIGHT_HOLD_SECONDS) && unlit.in_sight(&box_at, 0, &sunlit, SIGHT_HOLD_SECONDS), "no lamp, its sun shadow in view");
}

#[test]
fn a_shadow_only_in_unseen_zones_is_not_in_sight() {
    let reach = ShadowReach { within: (Vec3::ZERO, Vec3::ZERO), lamps: Vec::new(), lamps_made: 0, sun: None, min: Vec3::splat(-1.0), max: Vec3::ONE, zones: vec![3, 40] };
    let mut seen_zones = [0; 8];
    let sight = |seen_zones| Sight { frustum: None, seen_zones, level: None, sun: None };
    assert!(!sight(seen_zones).sees(&reach));
    seen_zones[1] = 1 << 8;
    assert!(sight(seen_zones).sees(&reach));
}

#[test]
fn a_mover_whose_box_grows_in_place_is_given_a_new_reach() {
    let sight = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None };
    let mut mover = MoverState { scored: vec![lit_from(Vec3::new(0.0, 300.0, 0.0), 1000.0)], ..MoverState::default() };
    mover.in_sight(&mover_at(Vec3::ZERO), 0, &sight, 0.0);
    let low_before = mover.reach.as_ref().map(|reach| reach.min);
    let grown = MoverBox { bounds: Bounds { min: [-200.0, -10.0, -10.0].into(), max: [200.0, 10.0, 10.0].into() } };
    mover.in_sight(&grown, 0, &sight, 0.0);
    let reach = mover.reach.as_ref().expect("a reach");
    assert!(reach.within.0.x <= -200.0 && reach.within.1.x >= 200.0);
    assert_ne!(Some(reach.min), low_before);
}

fn lamps_at(lamps: &[(u32, Vec3, f32)], shown: Vec<bool>) -> PickState {
    let mut lamps: Vec<Lit> = lamps.iter().map(|&(lamp, at, range)| Lit { lamp, at, falloff: LampFalloff { range, spot: None }, strength: 1.0, score: 0.0 }).collect();
    lamps.sort_unstable_by_key(|lit| lit.lamp);
    PickState { lamps, shown, ..PickState::default() }
}

fn picked(state: &mut PickState, bake: &LampBake) -> Vec<MoverLit> {
    state.choose_lamps(Vec3::ZERO, 0.016, &Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None }, bake);
    let mut out = MoverCasts::default();
    state.fill_lit(&mut out);
    out.lit
}

fn picked_lamps(state: &mut PickState, bake: &LampBake) -> Vec<u32> {
    picked(state, bake).iter().map(|lit| lit.lamp).collect()
}

fn scored_lamps(state: &PickState) -> Vec<u32> {
    state.movers.values().flat_map(|mover| mover.scored.iter().map(|(_, lit)| lit.lamp)).collect()
}

#[test]
fn a_mover_in_reach_of_four_lamps_scores_all_four_and_casts_from_the_brightest_alone() {
    let corners = [(13, Vec3::new(200.0, 100.0, 200.0)), (11, Vec3::new(-200.0, 100.0, 200.0)), (12, Vec3::new(200.0, 100.0, -200.0)), (10, Vec3::new(-200.0, 100.0, -200.0))];
    let mut state = lamps_at(&corners.map(|(lamp, at)| (lamp, at, 1000.0)), vec![true; 4]);
    let mover = mover_at(Vec3::new(0.0, 0.0, 50.0));
    let (center, half) = (Vec3::new(0.0, 0.0, 50.0), Vec3::splat(10.0));
    state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover);
    assert_eq!(picked(&mut state, &listing(&[10, 11, 12, 13], |lamp| lamp)), [MoverLit { mover: 0, lamp: 11, center, half }]);
    assert_eq!(scored_lamps(&state), [11, 13, 10, 12]);
}

#[test]
fn a_mover_keeps_its_lamp_until_another_gives_half_again_as_much() {
    let lit = |lamp: u32, score: f32| (lamp, Lit { lamp, at: Vec3::ZERO, falloff: LampFalloff { range: 100.0, spot: None }, strength: 1.0, score });
    let shown = [true; 3];
    assert_eq!(dominant_lamp(&[lit(1, 1.4), lit(2, 1.0)], &shown, Some(2)), Some(2), "1.4 is under 1.5 times");
    assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &shown, Some(2)), Some(1));
    assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &[true, false, true], None), Some(2), "a hidden lamp takes no shadow");
    assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &[true, false, false], None), None);
}

#[test]
fn a_lamp_a_wall_hides_from_every_point_of_the_movers_box_is_left_out() {
    let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 1000.0), (1, Vec3::new(500.0, 0.0, 0.0), 1000.0)], vec![true; 2]);
    state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
    let lamps = [(Vec3::new(100.0, 0.0, 0.0), 1000.0), (Vec3::new(500.0, 0.0, 0.0), 1000.0)];
    assert_eq!(picked_lamps(&mut state, &baked(&lamps, &[])), [0]);
    assert_eq!(scored_lamps(&state), [0, 1]);
    let wall = [[300.0, -4000.0, -4000.0], [300.0, 4000.0, -4000.0], [300.0, 4000.0, 4000.0], [300.0, -4000.0, -4000.0], [300.0, 4000.0, 4000.0], [300.0, -4000.0, 4000.0]];
    state.movers.clear();
    picked_lamps(&mut state, &baked(&lamps, &wall));
    assert_eq!(scored_lamps(&state), [0], "both lamps reach the box, the wall hides the far one");
}

#[test]
fn a_long_mover_picks_a_lamp_that_lights_only_its_far_end() {
    let lamps = [(Vec3::new(0.0, 100.0, 0.0), 400.0), (Vec3::new(3000.0, 100.0, 0.0), 400.0)];
    let mut state = lamps_at(&[(0, lamps[0].0, 400.0), (1, lamps[1].0, 400.0)], vec![true; 2]);
    state.bounds.insert(Entity::from_raw_u32(1).unwrap(), MoverBox { bounds: Bounds { min: [-100.0, -10.0, -10.0].into(), max: [3100.0, 10.0, 10.0].into() } });
    assert_eq!(picked_lamps(&mut state, &baked(&lamps, &[])).len(), 1);
    let mut scored = scored_lamps(&state);
    scored.sort_unstable();
    assert_eq!(scored, [0, 1], "neither lamp reaches the box's middle");
}

#[test]
fn lamps_that_share_a_shadow_make_one_pair() {
    let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 500.0), (1, Vec3::new(110.0, 0.0, 0.0), 900.0), (2, Vec3::new(-100.0, 0.0, 0.0), 500.0)], vec![true; 3]);
    state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
    picked_lamps(&mut state, &listing(&[0, 1, 2], |lamp| lamp.max(1)));
    let mut scored = scored_lamps(&state);
    scored.sort_unstable();
    assert_eq!(scored, [1, 2]);
}

#[test]
fn a_lamp_that_scores_nothing_or_is_not_shown_is_left_out() {
    let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 500.0), (1, Vec3::new(3000.0, 0.0, 0.0), 500.0), (2, Vec3::new(-100.0, 0.0, 0.0), 500.0)], vec![true, true, false]);
    state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
    assert_eq!(picked_lamps(&mut state, &listing(&[0, 1, 2], |lamp| lamp)), [0]);
}

#[test]
fn only_the_nearest_movers_are_lit_and_numbered_nearest_first() {
    let mut state = lamps_at(&[(0, Vec3::ZERO, 100_000.0)], vec![true]);
    let count = MOST_MOVERS as u32 + 10;
    let id = |rank: u32| Entity::from_raw_u32(rank + 1).unwrap();
    for rank in (0..count).rev() {
        state.bounds.insert(id(rank), mover_at(Vec3::new(10.0 * (rank + 1) as f32, 0.0, 0.0)));
    }
    assert_eq!(picked(&mut state, &listing(&[0], |lamp| lamp)).len(), MOST_MOVERS);
    for rank in 0..count {
        let expected = (rank < MOST_MOVERS as u32).then_some(rank);
        assert_eq!(state.numbers.get(&id(rank)).copied(), expected, "{rank}");
    }
}

#[test]
fn lit_pairs_are_sorted_by_lamp_then_mover() {
    let mut state = lamps_at(&[(5, Vec3::new(0.0, 100.0, 0.0), 2000.0), (2, Vec3::new(1000.0, 100.0, 0.0), 2000.0)], vec![true; 2]);
    for (number, x) in [(1, 900.0), (2, 100.0), (3, 200.0)] {
        state.bounds.insert(Entity::from_raw_u32(number).unwrap(), mover_at(Vec3::new(x, 0.0, 0.0)));
    }
    let pairs: Vec<(u32, u32)> = picked(&mut state, &listing(&[2, 5], |lamp| lamp)).iter().map(|lit| (lit.lamp, lit.mover)).collect();
    assert_eq!(pairs, [(2, 2), (5, 0), (5, 1)]);
}
