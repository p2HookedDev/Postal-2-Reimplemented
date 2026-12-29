use super::*;
use crate::effects::liquids::Side;
use crate::effects::liquids::layer::{LayerSlot, MOST_SLOTS};
use crate::gpu::shaders::shader_const;

const LAYER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));

fn fields(source: &str, name: &str) -> Vec<String> {
    let body = source.split(&format!("struct {name} {{")).nth(1).and_then(|rest| rest.split('}').next()).unwrap_or_default();
    body.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//")).map(|line| line.trim_end_matches(',').to_owned()).collect()
}

fn blast(at: Vector, radius: f32, push: f32) -> Blast {
    Blast { at, radius, push, way: Vector::ZERO }
}

fn blood_word() -> u32 {
    (f32::from((31 * 32 + 5) * KINDS as u16) + f32::from(FluidType::Blood as u8) + 0.98).to_bits()
}

fn body_at(x: f32, z: f32) -> [LiquidMover; 1] {
    [LiquidMover { key: 7, body: 1, at: Vector::new(x, 0.0, z), radius: 4.0, seen: true, part: MoverPart::Limb }]
}

#[test]
fn the_shader_knows_the_kicks() {
    assert_eq!(shader_const(LAYER, "REFILL") as f32, REFILL);
    assert_eq!(shader_const(LAYER, "THROWN") as f32, THROWN);
    assert_eq!(shader_const(LAYER, "EMPTIED_SCALE") as f32, EMPTIED_SCALE);
    assert_eq!(["BLAST", "MOVER", "TRAIL", "IMPULSE", "PICK"].map(|name| shader_const(LAYER, name) as u32), [BLAST, MOVER, TRAIL, IMPULSE, PICK]);
    assert_eq!(shader_const(LAYER, "BLOODY") as f32, BLOODY);
    assert_eq!(shader_const(LAYER, "KICK_BELOW") as f32 * TEXEL, BELOW);
    assert_eq!((shader_const(LAYER, "PROBES_FROM") as u32, shader_const(LAYER, "MOST_PROBES") as u32), (MOST_SLOTS, MOST_KICKS));
    assert_eq!((shader_const(LAYER, "KINDS") as u32, shader_const(LAYER, "SHARE_SCALE") as f32), (KINDS, SHARE_SCALE));
    let kick = ["x: f32", "y: f32", "z: f32", "reach: f32", "crater: f32", "push: f32", "way_x: f32", "way_y: f32", "age: f32", "wave: u32", "probe: u32", "kind: u32"];
    assert_eq!(fields(LAYER, "Kick"), kick);
    assert_eq!(Kick::min_size().get(), 4 * kick.len() as u64);
    let last = ["first_kick: u32", "kicks: u32", "plane: u32", "down: f32"].map(str::to_owned);
    assert_eq!(fields(LAYER, "Slot").last_chunk::<4>().cloned(), Some(last));
    assert_eq!(LayerSlot::min_size().get(), 4 * 18);
}

#[test]
fn a_shot_digs_a_crater_big_enough_to_see_and_an_explosion_a_wide_one() {
    let crater = |radius: f32| Blow::of(&blast(Vector::ZERO, radius, 450.0), 0.0, 1, 0).crater;
    assert_eq!(crater(48.0), LEAST_CRATER);
    assert_eq!(crater(10.0), 5.0, "never past half its reach");
    assert!((crater(200.0) / 200.0 - 0.26).abs() < 0.01);
    assert_eq!(crater(800.0), MOST_CRATER);
}

#[test]
fn a_blast_strikes_once_and_lingers_while_held_puddles_refill() {
    let mut kicks = Kicks::default();
    let many: Vec<Blast> = (0..10).map(|k| blast(Vector::new(k as f32, 0.0, 0.0), 48.0, 450.0)).collect();
    kicks.strike(&many, 1.0);
    assert_eq!(kicks.recent.len(), MOST_KICKS as usize);
    assert!(kicks.recent.iter().enumerate().all(|(probe, blow)| blow.wave == 1 && blow.probe == probe as u32));
    kicks.strike(&[blast(Vector::ZERO, 0.0, 450.0)], 1.1);
    assert!(kicks.recent.len() == MOST_KICKS as usize && kicks.recent.iter().all(|blow| blow.wave == 0), "struck once; a blast with no reach is none");
    assert_eq!(kicks.pending.len(), MOST_KICKS as usize);
    kicks.strike(&[], 1.0 + PROBE_WAIT + 0.01);
    assert!(kicks.pending.is_empty() && !kicks.recent.is_empty());
    kicks.strike(&[], 1.0 + REFILL + 0.01);
    assert!(kicks.recent.is_empty());
    kicks.wave = u32::MAX;
    kicks.strike(&many[..1], 0.0);
    assert_eq!(kicks.recent[0].wave, 1, "a wave is never 0");
}

#[test]
fn a_kick_is_handed_in_their_own_texels_to_the_tiles_whose_floor_it_reaches() {
    let mut kicks = Kicks::default();
    kicks.strike(&[blast(Vector::new(300.0, 10.0, 5.0), 48.0, 450.0)], 2.0);
    let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 5], ..LayerFrame::default() };
    let ground = [0.0, 0.0];
    let tiles: [(Vector, [f32; 2], u32); 5] = [
        (Vector::new(256.0, 0.0, 0.0), ground, 0),
        (Vector::new(0.0, 0.0, 0.0), ground, 1),
        (Vector::new(512.0, 0.0, 0.0), ground, 2),
        (Vector::new(256.0, 0.0, 0.0), [100.0, 120.0], 3),
        (Vector::new(256.0, 0.0, 0.0), [-200.0, -150.0], 4),
    ];
    kicks.hand(tiles.into_iter(), std::iter::empty(), 1.0, 2.5, &mut frame);
    let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
    assert_eq!(handed, [1, 1, 0, 0, 0], "beside it too; not beyond its reach, above it or far below");
    assert_eq!((frame.slots[0].first_kick, frame.slots[1].first_kick, frame.kicks.len()), (0, 1, 2));
    let kick = frame.kicks[0];
    assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.age, kick.wave, kick.kind), (22.0, 5.0, 6.0, 24.0, LEAST_CRATER / TEXEL, 0.5, 1, BLAST));
    assert_eq!(frame.kicks[1].x, 150.0);
}

#[test]
fn a_blast_beside_a_wall_reaches_its_tile_in_the_walls_texels_and_a_landing_does_not() {
    let mut kicks = Kicks::default();
    kicks.strike(&[blast(Vector::new(90.0, 20.0, 30.0), 48.0, 450.0)], 2.0);
    kicks.impulse(Vector::new(90.0, 20.0, 0.0), Vector::new(100.0, 0.0, 0.0), 0.0, IMPULSE_VOLUME, 2.0);
    let wall = |corner: Vector, normal: Vector, slot: u32| PlaneTile { corner, along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal, shift: 50.0, slot };
    let east = Vector::new(1.0, 0.0, 0.0);
    let planes = [wall(Vector::new(100.0, 0.0, 0.0), east * -1.0, 1), wall(Vector::new(200.0, 0.0, 0.0), east, 2), wall(Vector::new(100.0, 300.0, 0.0), east * -1.0, 3)];
    let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 4], ..LayerFrame::default() };
    kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), planes.into_iter(), 0.0, 2.5, &mut frame);
    let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
    assert_eq!(handed, [2, 1, 0, 0], "the floor takes the blast and the landing, the wall only the blast; none behind a wall or far along it");
    let kick = frame.kicks[frame.slots[1].first_kick as usize];
    assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.kind), (10.0, 15.0, -40.0, 24.0, LEAST_CRATER / TEXEL, BLAST));
}

#[test]
fn a_sliding_landing_pushes_along_its_slide_for_a_moment() {
    let mut kicks = Kicks::default();
    let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 1], ..LayerFrame::default() };
    let floor = || [(Vector::ZERO, [0.0, 0.0], 0)].into_iter();
    let at = Vector::new(10.0, 20.0, 0.0);
    kicks.impulse(at, Vector::new(0.0, 40.0, 0.0), 100.0, IMPULSE_VOLUME, 1.0);
    assert!(kicks.impulses.is_empty(), "too slow along the floor and into it");
    kicks.impulse(at, Vector::new(0.0, 200.0, 0.0), 100.0, IMPULSE_VOLUME, 1.0);
    kicks.strike(&[], 1.0);
    kicks.hand(floor(), std::iter::empty(), 0.0, 1.0, &mut frame);
    let [kick] = frame.kicks[..] else { panic!("{:?}", frame.kicks) };
    assert_eq!((kick.kind, kick.x, kick.y, kick.way_x, kick.way_y, kick.crater, kick.reach), (IMPULSE, 5.0, 10.0, 0.0, 1.0, 2.0, 6.0));
    assert!((kick.push - (200.0 + IMPULSE_RADIAL * 100.0)).abs() < 1e-3, "{}", kick.push);
    let later = 1.0 + IMPULSE_LIFE + 0.01;
    kicks.strike(&[], later);
    kicks.hand(floor(), std::iter::empty(), 0.0, later, &mut frame);
    assert!(frame.kicks.is_empty());
}

#[test]
fn landings_close_together_in_one_frame_push_as_one() {
    let mut kicks = Kicks::default();
    let at = Vector::new(10.0, 20.0, 0.0);
    kicks.impulse(at, Vector::new(100.0, 0.0, 0.0), 0.0, 2.0, 1.0);
    kicks.impulse(at + Vector::new(3.0, 0.0, 0.0), Vector::ZERO, 300.0, 2.0, 1.0);
    let [merged] = kicks.impulses[..] else { panic!("{:?}", kicks.impulses) };
    assert_eq!(merged.blow, Impulse::new(at, Vector::new(50.0, 0.0, 0.0), 150.0, 4.0, 1.0).blow);
    kicks.impulse(at, Vector::ZERO, 300.0, 2.0, 1.1);
    assert_eq!(kicks.impulses.len(), 2, "a later frame's landing pushes on its own");
    assert_eq!(kicks.impulses[1].blow.way, [0.0; 2], "one striking straight down pushes only outward");
    for k in 0..30 {
        kicks.impulse(Vector::new(100.0 * k as f32, 0.0, 0.0), Vector::new(100.0, 0.0, 0.0), 0.0, 1.0, 1.2);
    }
    assert_eq!(kicks.impulses.len(), MOST_IMPULSES);
    assert_eq!((kicks.impulses[0].blow.at.x, kicks.impulses[MOST_IMPULSES - 1].blow.at.x), (600.0, 2900.0), "the oldest are dropped");
}

#[test]
fn a_fast_landing_on_wet_ground_splashes_back_part_of_itself_and_keeps_its_volume() {
    let mut kicks = Kicks::default();
    let landing = |speed: f32| LiquidLanding { at: Vec3::new(5.0, 3.0, 6.0), normal: Vec3::Y, kind: FluidType::Blood, volume: 4.0, velocity: Vec3::new(100.0, -speed, 0.0) };
    let at = Vector::new(5.0, 6.0, 3.0);
    let mut splash = |speed: f32, now: f32| {
        let mut drops = Drops::default();
        let fed = kicks.splash_back(&landing(speed), at, now, &mut drops, usize::MAX);
        let thrown: f32 = drops.list.iter().map(|drop| drop.volume).sum();
        assert!((fed + thrown - 4.0).abs() < 1e-4, "{fed} fed, {thrown} thrown");
        drops.list
    };
    assert!(splash(300.0, 1.0).is_empty(), "dry ground");
    assert!(splash(100.0, 1.0).is_empty(), "too slow");
    let thrown = splash(300.0, 1.1);
    assert_eq!(thrown.len(), 9);
    let speed = landing(300.0).velocity.length();
    for drop in &thrown {
        assert!(drop.bounces == 1 && drop.sheet.is_none() && drop.kind == FluidType::Blood && drop.velocity.y > 0.0, "{drop:?}");
        assert!((SPLASHBACK_PACE[0] * speed - 1e-3..=SPLASHBACK_PACE[1] * speed + 1e-3).contains(&drop.velocity.length()), "{drop:?}");
        assert!((drop.volume - SPLASHBACK_SHARE * 4.0 / 9.0).abs() < 1e-5 && (SPLASHBACK_RADIUS[0]..=SPLASHBACK_RADIUS[1]).contains(&drop.radius));
    }
    let crowned: Vec<usize> = (0..10).map(|k| splash(500.0, 1.2 + 0.01 * k as f32).len()).collect();
    assert_eq!(crowned, [13, 13, 13, 0, 0, 0, 0, 0, 0, 0], "at most SPLASHBACK_RATE pieces a second, never part of a splash");
    let later = splash(500.0, 2.5);
    assert_eq!((later.len(), later.iter().filter(|drop| drop.sheet.is_some()).count()), (13, 1));
}

fn kicked(reach: f32, crater: f32, rise: f32) -> (f32, f32) {
    let side = reach.ceil() as i32 + 1;
    let (mut emptied, mut rim) = (0.0, 0.0);
    for (x, y) in (-side..side).flat_map(|y| (-side..side).map(move |x| (x, y))) {
        let away = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0);
        let (d, far) = (away.length(), away.with_z(rise).length());
        if far >= reach {
            continue;
        }
        let hole = crater * (1.0 - far / reach);
        if d <= hole {
            emptied += 1.0;
        } else {
            rim += (1.0 - THROWN) * hole * crater / (reach * far);
        }
    }
    (emptied, rim)
}

#[test]
fn the_rim_and_the_thrown_drops_keep_the_craters_volume() {
    for (radius, rise) in [(400.0, 0.0), (400.0, 80.0), (200.0, 40.0)] {
        let mut kicks = Kicks::default();
        kicks.strike(&[blast(Vector::new(0.0, 0.0, rise), radius, 450.0)], 0.0);
        let blow = kicks.recent[0];
        let (emptied, rim) = kicked(blow.reach / TEXEL, blow.crater / TEXEL, rise / TEXEL);
        let area = TEXEL * TEXEL;
        let mut drops = Drops::default();
        kicks.splash(&[(0, [1, (emptied * area * EMPTIED_SCALE) as u32, blood_word(), 0.0_f32.to_bits()])], Vec3::ZERO, &mut drops, usize::MAX);
        let thrown: f32 = drops.list.iter().map(|drop| drop.volume).sum();
        assert!(((rim * area + thrown) / (emptied * area) - 1.0).abs() < 0.01, "{radius} {rise}: {emptied} texels emptied, {rim} in the rim, {thrown} thrown");
        assert_eq!(drops.list.len(), SPLASH_DROPS[1] as usize);
    }
}

#[test]
fn a_deep_pool_throws_round_drops_and_crown_sheets_and_a_thin_one_nothing() {
    let mut kicks = Kicks::default();
    let struck = [Vector::new(10.0, 20.0, 2.0), Vector::new(90.0, 20.0, 2.0), Vector::new(170.0, 20.0, -2.0 * BELOW)];
    kicks.strike(&struck.map(|at| blast(at, 48.0, 1500.0)), 0.0);
    let probe = |emptied: f32| [1, (emptied * EMPTIED_SCALE) as u32, blood_word(), 0.0_f32.to_bits()];
    let mut drops = Drops::default();
    let probed = [(0, probe(20.0)), (1, probe(1.0)), (0, probe(20.0)), (2, probe(20.0))];
    kicks.splash(&probed, Vec3::ZERO, &mut drops, usize::MAX);
    assert_eq!(drops.list.len(), SPLASH_DROPS[0] as usize, "a shot's crater throws the fewest, a probe answers once and the room beneath splashes nothing");
    let thrown = THROWN * 20.0;
    let sheets = drops.list.iter().filter(|drop| drop.sheet.is_some()).count();
    assert_eq!((sheets, drops.list.iter().filter(|drop| drop.bounces == 1).count()), (1, 3));
    for drop in &drops.list {
        assert!(drop.kind == FluidType::Blood && (drop.volume * drops.list.len() as f32 - thrown).abs() < 1e-3, "{drop:?}");
        assert!(drop.velocity.y > 0.0 && (drop.at.y - (FILM + HOP_LIFT)).abs() < 1e-4 && drop.at.distance(Vec3::new(10.0, drop.at.y, 20.0)) <= LEAST_CRATER + 1e-4);
    }
    assert!(kicks.pending.is_empty(), "the thin pool's probe was answered too");
}

#[test]
fn a_splash_is_the_liquid_the_pool_holds() {
    let word = |kind: FluidType, share: f32| f32::from(kind as u8) + share * SHARE_SCALE;
    assert_eq!(splashed(word(FluidType::Puke, 0.5)), Some(FluidType::BloodyPuke));
    assert_eq!(splashed(word(FluidType::Puke, 0.05)), Some(FluidType::Puke));
    assert_eq!(splashed(word(FluidType::Urine, 0.2)), Some(FluidType::BloodyUrine));
    assert_eq!(splashed(word(FluidType::Gas, 0.0) + 16.0 * 40.0), Some(FluidType::Gas), "a burning pool splashes its fuel");
    assert_eq!(splashed(0.0), None);
}

#[test]
fn a_still_part_lying_on_the_floor_pushes_and_picks_nothing() {
    let mut kicks = Kicks::default();
    let lying = [LiquidMover { part: MoverPart::Torso, ..body_at(10.0, 4.0)[0] }];
    for step in 1..=10 {
        kicks.move_bodies(&lying, step as f32 / 60.0, |_, _| Some(0.0));
        assert!(kicks.movers.is_empty() && kicks.picks.is_empty(), "{:?}", kicks.picks);
    }
}

#[test]
fn a_moving_bodys_planted_foot_picks_up_on_the_floor_only_and_a_standing_bodys_does_not() {
    let mut kicks = Kicks::default();
    let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 2], ..LayerFrame::default() };
    let wall = PlaneTile { corner: Vector::new(14.0, -100.0, -100.0), along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal: Vector::new(-1.0, 0.0, 0.0), shift: 0.0, slot: 1 };
    let foot = LiquidMover { part: MoverPart::Foot(Side::Left), ..body_at(10.0, 4.0)[0] };
    let standing = [LiquidMover { key: 9, body: 2, ..foot }, LiquidMover { key: 10, body: 2, part: MoverPart::Pelvis, ..body_at(10.0, 40.0)[0] }];
    for step in 1..=10 {
        let now = step as f32 / 60.0;
        let pelvis = LiquidMover { key: 8, part: MoverPart::Pelvis, ..body_at(100.0 * now, 40.0)[0] };
        kicks.move_bodies(&[foot, pelvis, standing[0], standing[1]], now, |_, _| Some(0.0));
        kicks.strike(&[], now);
        kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), [wall].into_iter(), 0.5, now, &mut frame);
        let handed: Vec<u32> = frame.slots.iter().map(|slot| slot.kicks).collect();
        assert_eq!(handed, [u32::from(step > 1), 0], "its body moves from the second tick");
    }
    let kick = frame.kicks[0];
    assert_eq!((kick.x, kick.y, kick.z, kick.reach, kick.crater, kick.push, kick.way_x, kick.way_y), (5.0, 0.0, 4.5, 2.0, 2.0, 0.0, 0.0, 0.0));
    assert_eq!((kick.age, kick.wave, kick.probe, kick.kind), (0.0, 0, 0, PICK));
}

#[test]
fn a_head_pushes_but_never_picks() {
    let mut kicks = Kicks::default();
    for step in 0..=10 {
        let now = 1.0 + step as f32 / 60.0;
        kicks.move_bodies(&[LiquidMover { part: MoverPart::Head, ..body_at(100.0 * (now - 1.0), 4.0)[0] }], now, |_, _| Some(0.0));
        assert!(kicks.picks.is_empty(), "{:?}", kicks.picks);
    }
    assert_eq!(kicks.movers.len(), 1);
}

#[test]
fn a_part_keeps_its_load_slot_and_a_freed_slot_keeps_its_key_while_it_waits_four_frames() {
    let mut kicks = Kicks::default();
    let mut held = |frame: u16, keys: &[u64]| {
        let movers: Vec<LiquidMover> = keys.iter().map(|&key| LiquidMover { key, ..body_at(0.0, 40.0)[0] }).collect();
        kicks.move_bodies(&movers, f32::from(frame) / 60.0, |_, _| None);
        let mut held: Vec<(u32, u64)> = kicks.carriers().collect();
        held.sort_unstable();
        held
    };
    for frame in 1..=3 {
        assert_eq!(held(frame, &[1, 2]), [(0, 1), (1, 2)]);
    }
    assert_eq!(held(4, &[2]), [(0, 1), (1, 2)]);
    for frame in 5..=6 {
        assert_eq!(held(frame, &[2, 3]), [(0, 1), (1, 2), (2, 3)]);
    }
    assert_eq!(held(7, &[2, 3, 4]), [(0, 1), (1, 2), (2, 3), (3, 4)]);
    assert_eq!(held(8, &[2, 3, 4, 5]), [(0, 5), (1, 2), (2, 3), (3, 4)]);
}

#[test]
fn a_hidden_bodys_pelvis_stands_in_for_its_feet_on_the_floor_below_it() {
    let mut kicks = Kicks::default();
    let floor = |at: Vector, reach: f32| (at.z <= reach).then_some(0.0);
    let hidden = |x: f32| LiquidMover { key: 8, radius: 9.0, seen: false, part: MoverPart::Pelvis, ..body_at(x, 40.0)[0] };
    for step in 0..=10 {
        let now = 1.0 + step as f32 / 60.0;
        let pelvis = hidden(100.0 * (now - 1.0));
        kicks.move_bodies(&[pelvis, LiquidMover { key: 9, seen: true, ..pelvis }], now, floor);
    }
    let [pushing] = kicks.movers[..] else { panic!("{:?}", kicks.movers) };
    assert_eq!((pushing.at.z, pushing.crater, pushing.kind), (STAND_IN, STAND_IN, MOVER));
    let [pick] = kicks.picks[..] else { panic!("{:?}", kicks.picks) };
    assert_eq!((pick.at.z, pick.crater, pick.probe, pick.kind), (STAND_IN, STAND_IN, 0, PICK));
}

#[test]
fn a_wading_body_pushes_the_liquid_and_marks_its_groove_at_its_spacing() {
    let mut kicks = Kicks::default();
    let speed = 100.0;
    for step in 0..=60 {
        let now = 1.0 + step as f32 / 60.0;
        kicks.move_bodies(&body_at(speed * (now - 1.0), 4.0), now, |_, _| Some(0.0));
    }
    let [pushing] = kicks.movers[..] else { panic!("{:?}", kicks.movers) };
    assert_eq!((pushing.kind, pushing.reach, pushing.crater, pushing.way), (MOVER, 10.0, 4.0, [1.0, 0.0]));
    assert!((pushing.push - speed).abs() < 0.1, "{}", pushing.push);
    let marks: Vec<f32> = kicks.trail.iter().map(|blow| blow.at.x).collect();
    assert_eq!(marks.len(), 12, "{marks:?}");
    assert!(kicks.trail.iter().all(|blow| blow.kind == TRAIL && blow.push == 0.0));
    assert!(marks.windows(2).all(|pair| (LEAST_TRAIL..LEAST_TRAIL + 1.0).contains(&(pair[1] - pair[0]))), "{marks:?}");
    let mut frame = LayerFrame { slots: vec![LayerSlot::default(); 1], ..LayerFrame::default() };
    kicks.hand([(Vector::ZERO, [0.0, 0.0], 0)].into_iter(), std::iter::empty(), 0.0, 2.0, &mut frame);
    let kinds = frame.kicks.iter().fold([0; 5], |mut kinds, kick| {
        kinds[kick.kind as usize] += 1;
        kinds
    });
    assert_eq!(kinds, [0, 1, 12, 0, 1]);
}

#[test]
fn sustained_jets_do_not_stack_or_consume_nearby_drop_impulses() {
    let mut kicks = Kicks::default();
    let mut hit = p2_handoff::FluidHit { feeder: ObjectId::from_index(1), kind: FluidType::Urine, at: Vector::ZERO, normal: Vector::new(0.0, 0.0, 1.0), seconds: 0.01, quantity: 1.0 };
    for i in 0..165 {
        hit.at.x = i as f32;
        kicks.jet(&hit, Vector::ZERO, 300.0, 1.0, i as f32);
    }
    kicks.impulse(hit.at, Vector::ZERO, 300.0, 1.0, 164.0);
    hit.feeder = ObjectId::from_index(2);
    kicks.jet(&hit, Vector::ZERO, 300.0, 1.0, 164.0);
    assert_eq!(kicks.impulses.len(), 3);
    assert_eq!(kicks.impulses[0].blow.at, hit.at);
    assert_eq!(kicks.impulses[0].blow.push, kicks.impulses[2].blow.push);
}

#[test]
fn a_body_falling_fast_onto_the_floor_splashes_once() {
    let mut kicks = Kicks::default();
    let mut struck = Vec::new();
    for step in 0..30 {
        let now = 1.0 + step as f32 / 60.0;
        let z = (40.0 - 300.0 * (now - 1.0)).max(4.0);
        kicks.move_bodies(&body_at(0.0, z), now, |_, _| Some(0.0));
        let falls = kicks.falls.len();
        kicks.strike(&[], now);
        if falls > 0 {
            struck.extend(kicks.recent.iter().copied());
        }
    }
    let [blow] = struck[..] else { panic!("{struck:?}") };
    assert_eq!((blow.kind, blow.crater, blow.reach, blow.probe, blow.wave), (BLAST, 4.0, 12.0, 0, 1));
    assert!((blow.push - FALL_PUSH * 300.0).abs() < 1.0, "{}", blow.push);
}
