use super::*;
use crate::gpu::shaders::shader_const;
use bevy::ecs::world::{CommandQueue, World};

struct Flat(f32);

impl Floor for Flat {
    fn floor_below(&self, from: Vector, _reach: f32) -> Option<f32> {
        (from.x < 100.0).then_some(self.0)
    }

    fn clear(&self, _from: Vector, _to: Vector) -> bool {
        true
    }
}

#[test]
fn fluid_life_follows_the_game_detail() {
    assert_eq!([1, 4, 5, 6, 10, 11].map(|detail| fluid_life(detail, 30.0)), [18.0, 27.0, 30.0, 60.0, 180.0, 3600.0]);
    assert_eq!([-3, 0, 12, 99].map(|detail| fluid_life(detail, 30.0)), [18.0, 18.0, 3600.0, 3600.0]);
    assert_eq!(fluid_life(NORMAL_FLUID_DETAIL, FILM_LIFE), 4.0);
}

#[test]
fn the_shaders_know_the_layout() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    assert_eq!(shader_const(layer, "SIDE"), f64::from(SIDE));
    assert_eq!(shader_const(layer, "APRON"), f64::from(APRON));
    assert_eq!(shader_const(layer, "TEXEL_UU"), f64::from(TEXEL));
    assert_eq!(shader_const(projector, "POOL_SIDE"), f64::from(SIDE));
    assert_eq!(shader_const(projector, "POOL_APRON"), f64::from(APRON));
    assert_eq!(shader_const(projector, "POOL_SLOT_SIDE"), f64::from(SLOT_SIDE));
    assert_eq!(shader_const(projector, "POOL_SLOTS_SIDE"), f64::from(SLOTS_SIDE));
    assert_eq!(shader_const(projector, "POOL_TEXEL_UU"), f64::from(TEXEL));
    assert_eq!(shader_const(projector, "POOL_FILM") as f32, FILM);
    assert_eq!(shader_const(projector, "POOL_PASTE_FILM") as f32, PASTE_FILM);
    assert_eq!(shader_const(layer, "PASTE_FILM") as f32, PASTE_FILM);
    assert_eq!((film_of(FluidType::Puke), film_of(FluidType::Gas)), (PASTE_FILM, FILM));
    assert_eq!(shader_const(layer, "SHAPE_REACH") as f32, SHAPE_REACH);
    assert!(f64::from(SHAPE_REACH) >= 1.0 + shader_const(layer, "SHAPE_LOBE") + shader_const(layer, "SHAPE_BUMP"), "the farthest lobe lies within the reach");
    assert_eq!(shader_const(layer, "WET") as u32, WET);
    assert_eq!(WET, 1 << WAYS.len(), "the side bits lie below the wet bit");
    let (no_floor, height_most, drawn) = (shader_const(layer, "NO_FLOOR"), shader_const(layer, "HEIGHT_MOST"), shader_const(projector, "POOL_NO_FLOOR"));
    assert!(height_most < drawn && no_floor > drawn && no_floor < 65504.0, "a half float tells a missing floor from any height");
}

#[test]
fn mixed_liquids_are_kept_as_their_carrier_with_a_blood_share() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    assert_eq!(shader_const(layer, "BLOODY_PUKE_SHARE") as f32, BLOODY_PUKE_SHARE);
    let urine = shader_const(layer, "BLOODY_URINE_SHARE");
    assert!(urine > 0.0 && urine < 1.0);
    let bloody = film_of(FluidType::BloodyPuke);
    assert!((bloody - (FILM + (PASTE_FILM - FILM) * (1.0 - BLOODY_PUKE_SHARE))).abs() < 1e-6 && bloody > FILM && bloody < PASTE_FILM);
    assert_eq!((film_of(FluidType::BloodyUrine), film_of(FluidType::Blood)), (FILM, FILM));
}

#[test]
fn a_held_source_draws_one_blot_in_every_tile_it_spans() {
    let puddle = Feeding { at: Vector::new(250.4, -30.2, 12.0), radius: 20.0, kind: FluidType::Blood, feed: Feed::Hold(FILM), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    let (here, beside) = (layer_source(&puddle, Vector::new(125.2, 49.0, 0.0), 12.0, [0.0; 2]), layer_source(&puddle, Vector::new(-2.8, 49.0, 0.0), 12.0, [0.0; 2]));
    assert_eq!(here.seed, beside.seed);
    let other = layer_source(&Feeding { at: Vector::new(260.0, -30.0, 12.0), ..puddle }, Vector::ZERO, 12.0, [0.0; 2]);
    assert_ne!(here.seed, other.seed);
    assert_eq!((puddle.reach(), Feeding { feed: Feed::Add(5.0), ..puddle }.reach()), (20.0 * SHAPE_REACH, 20.0));
}

#[test]
fn jet_direction_uses_the_outline_word_without_changing_volume_or_ignition() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    assert_eq!(shader_const(layer, "JET") as u32, JET);
    let jet = Feeding {
        at: Vector::ZERO, radius: 4.0, kind: FluidType::Gas, feed: Feed::Jet(0.5, Vector::new(-0.5, 0.75, 0.0)), burning: true, normal: Vector::new(0.0, 0.0, 1.0),
    };
    let source = layer_source(&jet, Vector::ZERO, 0.0, [0.0; 2]);
    assert_eq!((source.adds, source.amount), (ADDS | JET | BURNING, 0.5));
    assert_eq!((source.seed as i16, (source.seed >> 16) as i16), (-16384, 24575));
    assert!(jet.reach() >= 1.55 * jet.radius);
}

#[test]
fn the_shaders_agree_on_the_fire() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    assert_eq!(shader_const(layer, "SCORCH_LIFE") as f32, SCORCH_LIFE);
    assert_eq!((shader_const(layer, "ADDS") as u32, shader_const(layer, "BURNING") as u32), (ADDS, BURNING));
    assert_eq!(shader_const(layer, "FIRE_BASE"), shader_const(projector, "POOL_FIRE_BASE"));
    assert_eq!(shader_const(layer, "LEVELS"), shader_const(projector, "POOL_FIRE_LEVELS"));
    let kinds = [
        ("GAS", FluidType::Gas),
        ("URINE", FluidType::Urine),
        ("BLOOD", FluidType::Blood),
        ("PUKE", FluidType::Puke),
        ("BLOODY_PUKE", FluidType::BloodyPuke),
        ("BLOODY_URINE", FluidType::BloodyUrine),
        ("NAPALM", FluidType::Napalm),
    ];
    for (name, kind) in kinds {
        assert_eq!(shader_const(layer, name), f64::from(kind as u8), "{name}");
    }
    let (kinds, levels, base) = (shader_const(layer, "KINDS"), shader_const(layer, "LEVELS"), shader_const(layer, "FIRE_BASE"));
    assert!(kinds > f64::from(FluidType::Napalm as u8) && levels < 32.0, "kind and scorch fit their places");
    assert!(base + levels * 33.0 < 2048.0, "a half float holds every fire code exactly");
    assert!((levels * 33.0 + 1.0) * kinds <= 16384.0, "the blood share keeps its precision above the fire");
}

#[test]
fn a_floor_is_traced_in_bevy_heights_with_walls_where_none_is() {
    let key = TileKey { x: 0, y: 0, layer: 0 };
    let floors = trace_floor(&Flat(-20.0), key, &[Seed { texel: 0, top: 4.0, reach: REACH, came: None }], &[], &[], 5.0);
    assert_eq!(floors.len(), TEXELS);
    assert_eq!((floors[0], floors[49], floors[SIDE as usize * 90 + 7]), (-15.0, -15.0, -15.0));
    assert_eq!(floors[50], WALL, "texel 50's middle lies at x 101");
    assert_eq!(floor_span(&floors), Some([-15.0, -15.0]));
    assert_eq!(floor_under(key, &floors, Vector::new(3.0, 3.0, 0.0), 5.0), Some(-20.0));
    assert_eq!(floor_under(key, &floors, Vector::new(150.0, 3.0, 0.0), 5.0), None, "a wall");
    assert_eq!(floor_under(key, &floors, Vector::new(-3.0, 3.0, 0.0), 5.0), Some(-20.0), "beyond the tile, its nearest texel");
    assert!(trace_floor(&Flat(-20.0), key, &[], &[], &[], 5.0).iter().all(|&z| z >= WALL), "nothing traced without a seed");
}

struct Hill {
    slope: f32,
    step: f32,
}

impl Floor for Hill {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        let z = self.slope * from.x + if from.x > 100.0 { self.step } else { 0.0 };
        (z <= from.z && z >= from.z - reach).then_some(z)
    }

    fn clear(&self, _from: Vector, _to: Vector) -> bool {
        true
    }
}

#[test]
fn a_trace_follows_a_hill_and_a_drop_but_not_a_cliff() {
    let key = TileKey { x: 0, y: 0, layer: 0 };
    let seed = [Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }];
    let hill = trace_floor(&Hill { slope: 0.6, step: 0.0 }, key, &seed, &[], &[], 5.0);
    assert!(hill.iter().all(|&z| z < WALL), "the whole slope is floor");
    assert!((hill[SIDE as usize - 1] - (0.6 * 255.0 + 5.0)).abs() < 1e-3, "153 units up the hill: {}", hill[SIDE as usize - 1]);
    let drop = trace_floor(&Hill { slope: 0.0, step: -60.0 }, key, &seed, &[], &[], 0.0);
    assert_eq!((drop[49], drop[50]), (0.0, -60.0), "a ledge is stepped down");
    let cliff = trace_floor(&Hill { slope: 0.0, step: 40.0 }, key, &seed, &[], &[], 0.0);
    assert_eq!((cliff[49], cliff[50]), (0.0, WALL), "a step taller than a stair stops the trace");
}

struct Crate;

impl Floor for Crate {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        let z = if (50.0..70.0).contains(&from.x) && from.y < 20.0 { 40.0 } else { 0.0 };
        (z <= from.z && z >= from.z - reach).then_some(z)
    }

    fn clear(&self, _from: Vector, _to: Vector) -> bool {
        true
    }
}

#[test]
fn a_layer_begun_on_a_crate_leaves_the_ground_to_the_layer_below() {
    let key = TileKey { x: 0, y: 0, layer: 0 };
    let ground = Arc::new(trace_floor(&Crate, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 5.0));
    assert_eq!((ground[30], ground[0]), (WALL, 5.0), "the crate stands taller than a stair");
    let on_crate = [Seed { texel: 30, top: 40.0 + STEP_UP, reach: REACH, came: None }];
    let top = trace_floor(&Crate, key, &on_crate, &[ground], &[], 5.0);
    assert_eq!((top.iter().filter(|&&z| z < WALL).count(), top[30], top[0]), (100, 45.0, WALL), "the crate's 10 by 10 texels and no more");
    assert!(trace_floor(&Crate, key, &on_crate, &[], &[], 5.0).iter().all(|&z| z < WALL), "alone it steps down onto all the ground");
}

struct Room;

impl Room {
    fn boxed(at: Vector) -> bool {
        (140.0..180.0).contains(&at.x) && (20.0..60.0).contains(&at.y)
    }
}

impl Floor for Room {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        let ground = if from.x > 200.0 { 10.0 } else { 0.0 };
        let z = if Self::boxed(from) && from.z >= 40.0 { 40.0 } else { ground };
        (z <= from.z && z >= from.z - reach).then_some(z)
    }

    fn clear(&self, from: Vector, to: Vector) -> bool {
        let wall = (from.y < 100.0) != (to.y < 100.0) && !(60.0..80.0).contains(&from.x);
        let border = (from.x < 0.0) != (to.x < 0.0);
        let in_box = |at: Vector| Self::boxed(at) && at.z < 40.0;
        !wall && !border && !in_box(from) && !in_box(to)
    }
}

#[test]
fn a_flood_stops_at_thin_walls_and_boxes_but_climbs_a_step() {
    let (key, side) = (TileKey { x: 0, y: 0, layer: 0 }, SIDE as usize);
    let west = Arc::new(vec![5.0; TEXELS]);
    let floors = trace_floor(&Room, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[((-1, 0), west)], 5.0);
    let at = |i: usize, j: usize| floors[j * side + i];
    let crossings: Vec<usize> = (0..side).filter(|&i| at(i, 49) < WALL && at(i, 50) < WALL).collect();
    assert_eq!(crossings, (30..40).collect::<Vec<_>>(), "the wall is crossed only at its gap");
    assert!(at(10, 49) < WALL && at(10, 50) == WALL && at(10, 51) < WALL, "beyond the wall is reached through the gap, with a dry texel along it");
    assert!((70..90).all(|i| (10..30).all(|j| at(i, j) == WALL)), "no floor under the box");
    assert_eq!((at(99, 5), at(100, 5)), (5.0, 15.0), "a 10 unit step is climbed");
    assert!((0..side).all(|j| at(0, j) == WALL) && at(1, 5) == 5.0, "a wall on the border with a traced tile parts this tile's texel");
}

fn traced(layer: &mut LiquidLayer, key: TileKey, floors: Vec<f32>) -> u32 {
    let slot = layer.free.pop().expect("a free slot");
    let mut tile = Tile::new(slot, 0.0, 0.0, 0.0, None);
    (tile.span, tile.floors) = (floor_span(&floors), Some(Arc::new(floors)));
    layer.tiles.insert(key, tile);
    slot
}

#[test]
fn tiles_beside_each_other_link_both_ways_where_their_floors_meet() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut layer = LiquidLayer::default();
    layer.reset(&mut commands, 8);
    let at = |key: TileKey, z: f32| trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: z + STEP_UP, reach: REACH, came: None }], &[], &[], 0.0).iter().map(|&floor| floor + z).collect::<Vec<_>>();
    let (here, east, deck, north_east) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 1 }, TileKey { x: 1, y: 1, layer: 0 });
    let here_slot = traced(&mut layer, here, at(here, 0.0));
    let east_slot = traced(&mut layer, east, at(east, 0.0));
    traced(&mut layer, deck, at(deck, 100.0));
    let corner_slot = traced(&mut layer, north_east, at(north_east, 3.0));
    layer.relink();
    assert_eq!((layer.tiles[&here].links[5], layer.tiles[&east].links[3]), (east_slot as i32, here_slot as i32));
    assert_eq!(layer.tiles[&deck].links[3], -1, "a deck 100 units up is not the same floor");
    assert_eq!((layer.tiles[&here].links[8], layer.tiles[&north_east].links[0]), (corner_slot as i32, here_slot as i32));
    assert_eq!(layer.tiles[&here].links[4], here_slot as i32);
    layer.drop_tile(east, &mut commands);
    assert!(layer.links_stale);
    layer.relink();
    assert_eq!(layer.tiles[&here].links[5], -1, "a dropped tile's slot is no longer linked");
}

#[test]
fn liquid_at_an_unjoined_edge_grows_the_tile_beyond_once() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 8);
    let key = TileKey { x: 0, y: 0, layer: 0 };
    let slot = traced(&mut layer, key, trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0));
    let level = Level { collision: None, origin: Vec3::ZERO, now: 5.0 };
    let mut reached = vec![0; 8];
    reached[slot as usize] = 2 | WET;
    layer.reached.clone_from(&reached);
    layer.frame(&[], level, 0, &mut commands, &mut frame);
    assert!(layer.tiles.contains_key(&TileKey { x: 1, y: 0, layer: 0 }), "liquid at the east edge made the east tile");
    assert_eq!((layer.tiles[&key].grown, layer.tiles[&key].wet), (2, 5.0));
    assert!(layer.reached.is_empty(), "a reach word is acted on once");
    layer.reached = reached;
    layer.frame(&[], level, 0, &mut commands, &mut frame);
    assert!(!layer.tiles.contains_key(&TileKey { x: 1, y: 0, layer: 1 }), "a side grows one tile");
    assert_eq!(frame.slots[slot as usize].mid, 0.0);
    let floors = layer.tiles[&key].floors.clone();
    layer.tiles.get_mut(&TileKey { x: 1, y: 0, layer: 0 }).expect("the east tile").floors = floors;
    layer.relink();
    assert_eq!(layer.tiles[&key].grown, 0, "once joined, the side may grow again after the east tile is given up");
}

#[test]
fn a_tile_still_holding_liquid_is_given_up_after_a_dry_one() {
    let (mut wet, dry) = (Tile::new(0, 0.0, 0.0, 0.0, None), Tile::new(1, 0.0, 0.0, 1.0, None));
    wet.wet = 9.0;
    let tiles: FxHashMap<u32, Tile> = [(0, wet), (1, dry)].into_iter().collect();
    assert_eq!(idlest(&tiles, 10.0).map(|(key, _)| key), Some(1));
}

#[test]
fn volume_added_while_a_floor_is_traced_waits_for_it() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 8);
    let key = TileKey { x: 0, y: 0, layer: 0 };
    let (open, gate) = std::sync::mpsc::channel::<()>();
    let floors = trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0);
    let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(async move {
        gate.recv().ok();
        floors
    });
    let slot = layer.free.pop().expect("a free slot");
    layer.tiles.insert(key, Tile::new(slot, 0.0, 0.0, 0.0, Some(task)));
    let level = Level { collision: None, origin: Vec3::ZERO, now: 0.0 };
    let drop = Feeding { at: Vector::new(128.0, 128.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    let puddle = Feeding { feed: Feed::Hold(FILM), ..drop };
    layer.frame(&[drop, puddle], level, 0, &mut commands, &mut frame);
    assert_eq!((frame.slots[slot as usize].sources, layer.tiles[&key].pending.len()), (0, 1), "the drop waits and the puddle comes again");
    open.send(()).ok();
    while !layer.tiles[&key].tracing.as_ref().is_some_and(Task::is_finished) {
        std::thread::yield_now();
    }
    layer.frame(&[], level, 0, &mut commands, &mut frame);
    assert_eq!((frame.slots[slot as usize].sources, frame.floors.len()), (1, 1), "the drop lands with the floor");
    assert!(layer.tiles[&key].pending.is_empty());
}

struct Fence;

impl Floor for Fence {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        (from.z >= 0.0 && from.z - reach <= 0.0).then_some(0.0)
    }

    fn clear(&self, from: Vector, to: Vector) -> bool {
        (from.x < TILE) == (to.x < TILE)
    }
}

#[test]
fn tiles_traced_at_the_same_time_are_parted_by_a_wall_on_their_border_once_both_land() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let (mut layer, mut frame) = (LiquidLayer::default(), LayerFrame::default());
    layer.reset(&mut commands, 8);
    let (west, east) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 0 });
    for key in [west, east] {
        let floors = trace_floor(&Fence, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0);
        assert!(floors.iter().all(|&z| z < WALL), "neither trace sees the wall on the border");
        let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(async move { floors });
        let slot = layer.free.pop().expect("a free slot");
        layer.tiles.insert(key, Tile::new(slot, 0.0, 0.0, 0.0, Some(task)));
    }
    while !layer.tiles.values().all(|tile| tile.tracing.as_ref().is_some_and(Task::is_finished)) {
        std::thread::yield_now();
    }
    let mut by_slot: Vec<Vec<LayerSource>> = vec![Vec::new(); 8];
    let landed: Vec<TileKey> = layer.tiles.iter_mut().filter_map(|(&key, tile)| take_trace(tile, &mut frame, &mut by_slot).then_some(key)).collect();
    layer.wall_late_borders(&Fence, &landed, 0.0, &mut frame);
    let floors = |key: &TileKey| layer.tiles[key].floors.clone().expect("a traced floor");
    let (here, there) = (floors(&west), floors(&east));
    assert!(border(1, 0).all(|(a, b)| here[a] == WALL || there[b] == WALL), "every pair across the wall is parted");
    assert_eq!(here.iter().chain(there.iter()).filter(|&&z| z == WALL).count(), SIDE as usize, "by one dry texel a row");
    for tile in layer.tiles.values() {
        assert!(frame.floors.iter().any(|(slot, uploaded)| *slot == tile.slot && tile.floors.as_ref().is_some_and(|floors| Arc::ptr_eq(floors, uploaded))), "the GPU gets the parted floor");
    }
    layer.relink();
    assert_eq!((layer.tiles[&west].links[5], layer.tiles[&east].links[3]), (-1, -1), "no link across the wall");
}

struct Face(Vector);

impl Surfaces for Face {
    fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
        (from.x < 100.0 && from.y < 50.0 && to.y >= 50.0).then(|| (from + (to - from) * ((50.0 - from.y) / (to.y - from.y)), self.0))
    }
}

struct Slab(Vector, f32);

impl Surfaces for Slab {
    fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
        let (a, b) = (from.dot(self.0) - self.1, to.dot(self.0) - self.1);
        (a > 0.0 && b <= 0.0).then(|| (from + (to - from) * (a / (a - b)), self.0))
    }
}

#[test]
fn plane_keys_snap_walls_ceilings_and_overhangs() {
    let wall = PlaneKey::at(Vector::new(10.0, 50.6, 100.0), Vector::new(0.0, -1.0, 0.0));
    assert_eq!(wall, PlaneKey { yaw: 48, pitch: 0, offset: -25, u: 0, v: 0 });
    assert!((wall.across() - Vector::new(0.0, 0.0, 1.0)).size() < 1e-5, "v runs up a wall");
    let ceiling = PlaneKey::at(Vector::new(10.0, 20.0, 300.0), Vector::new(0.3, 0.0, -0.999));
    assert_eq!(ceiling, PlaneKey { yaw: 0, pitch: -9, offset: -150, u: 0, v: 0 });
    let tilt = 40_f32.to_radians();
    let overhang = PlaneKey::at(Vector::new(10.0, 20.0, 30.0), Vector::new(tilt.cos(), 0.0, -tilt.sin()));
    assert_eq!((overhang.yaw, overhang.pitch), (0, -4));
    assert!((overhang.normal() - Vector::new(tilt.cos(), 0.0, -tilt.sin())).size() < 1e-5);
}

#[test]
fn a_plane_decal_projects_along_the_normal_from_its_low_corner() {
    let wall = PlaneKey::at(Vector::new(10.0, 50.6, 100.0), Vector::new(0.0, -1.0, 0.0));
    let corner = wall.corner();
    assert!(corner.x.abs() < 1e-3 && (corner.y - 50.0).abs() < 1e-3 && corner.z.abs() < 1e-3);
    let transform = plane_decal_transform(wall, Vec3::new(1.0, 2.0, 3.0));
    assert!(transform.rotation.mul_vec3(Vec3::Z).abs_diff_eq(Vec3::NEG_Z, 1e-5));
    assert!(transform.transform_point(Vec3::new(-0.5, 0.5, 0.0)).abs_diff_eq(Vec3::new(1.0, 2.0, 53.0), 1e-3), "texel 0 at the low corner, as on a floor");
    let ceiling = PlaneKey::at(Vector::new(10.0, 20.0, 300.0), Vector::new(0.0, 0.0, -1.0));
    let transform = plane_decal_transform(ceiling, Vec3::ZERO);
    assert!(transform.rotation.mul_vec3(Vec3::Z).abs_diff_eq(Vec3::NEG_Y, 1e-5), "a ceiling's decal projects up into it");
    assert!(transform.transform_point(Vec3::new(-0.5, 0.5, 0.0)).abs_diff_eq(Vec3::new(0.0, 300.0, 0.0), 1e-3));
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    assert_eq!(shader_const(projector, "POOL_WALL_REACH_UU") as f32, WALL_FIT);
    assert_eq!(WALL_FIT, 6.0);
    assert_eq!(shader_const(projector, "POOL_FACE_MATCH") as f32, FACE_MATCH);
    assert_eq!(shader_const(projector, "POOL_WALL_TILE") as u32, WALL_TILE_TAG);
    assert_eq!(WALL_TILE_TAG & (LIQUID_DECAL_TAG | 0xff00 | shader_const(projector, "PUKE_SPLAT") as u32), 0);
}

#[test]
fn a_wall_is_traced_on_its_face_and_nothing_else() {
    let key = PlaneKey::at(Vector::new(10.0, 50.0, 100.0), Vector::new(0.0, -1.0, 0.0));
    let faces = trace_plane(&Face(Vector::new(0.0, -1.0, 0.0)), key, 3.0);
    assert_eq!(faces.len(), TEXELS);
    assert_eq!((faces[0], faces[49], faces[SIDE as usize * 7 + 3]), (-47.0, -47.0, -47.0), "one offset over the face");
    assert_eq!(faces[50], WALL, "texel 50's middle lies at x 101");
    assert!(trace_plane(&Face(Vector::new(0.0, 0.0, 1.0)), key, 3.0).iter().all(|&offset| offset >= WALL), "a floor is no wall's face");
}

#[test]
fn a_ceiling_and_an_overhang_are_traced_where_they_were_hit() {
    let at = Vector::new(10.0, 20.0, 30.0);
    let overhang = Vector::new(1.0, 0.0, -1.0) * std::f32::consts::FRAC_1_SQRT_2;
    for normal in [Vector::new(0.0, 0.0, -1.0), overhang] {
        let key = PlaneKey::at(at, normal);
        let faces = trace_plane(&Slab(normal, at.dot(normal)), key, 0.0);
        let local = (key.flat(at) - Vector::new(key.u as f32 * TILE, key.v as f32 * TILE, 0.0)) * (1.0 / TEXEL);
        let texel = local.y.floor() as usize * SIDE as usize + local.x.floor() as usize;
        assert_eq!(faces[texel], key.plane(), "the face under the hit at {normal:?}");
        assert!(trace_plane(&Slab(-normal, -at.dot(normal)), key, 0.0).iter().all(|&offset| offset >= WALL), "a face turned away is not this plane's");
    }
}

#[test]
fn quantized_wall_search_keeps_orientation_and_first_tie() {
    let mut layer = LiquidLayer::default();
    for yaw in -1..=YAWS {
        for pitch in CEILING - 1..=TOP_PITCH + 1 {
            let at = Vector::new(-256.0 + yaw as f32, pitch as f32 * 33.25, 30.0);
            let key = PlaneKey::on(yaw, pitch, at);
            let [u, v] = column(key.flat(at));
            let offset = (at.dot(key.normal()) / PLANE_SNAP).round() as i32;
            assert_eq!((key.u, key.v, key.offset), (u, v, offset));
            let normal = key.normal();
            let snap = PlaneKey::at(at, normal);
            layer.planes.clear();
            assert_eq!(layer.plane_near(at, normal, &layer.plane_directions()), snap);
            let mut expected = snap;
            let mut best = f32::INFINITY;
            for turn in -1..=1 {
                for tilt in -1..=1 {
                    for step in -2..=2 {
                        let near = PlaneKey::on(snap.yaw + turn, snap.pitch + tilt, at);
                        let candidate = PlaneKey { offset: near.offset + step, ..near };
                        if (candidate.offset + candidate.yaw).rem_euclid(3) != 0 {
                            continue;
                        }
                        layer.planes.insert(candidate, Tile::new(0, 0.0, 0.0, 0.0, None));
                        let off = (at.dot(candidate.normal()) - candidate.plane()).abs();
                        if off <= PLANE_JOIN && off < best {
                            best = off;
                            expected = candidate;
                        }
                    }
                }
            }
            assert_eq!(layer.plane_near(at, normal, &layer.plane_directions()), expected);
        }
    }
}

#[test]
fn nearby_floor_search_preserves_height_order_and_edge_reach() {
    let mut layer = LiquidLayer::default();
    let base = TileKey { x: -1, y: 1, layer: 0 };
    let at = base.corner() + Vector::new(1.0, 1.0, 0.0);
    for (index, z) in [0.0, 4.0, -4.0, WALL].into_iter().enumerate() {
        let mut tile = Tile::new(index as u32, z, z, 0.0, None);
        if index != 0 {
            tile.span = Some([z; 2]);
            tile.floors = Some(Arc::new(vec![z; (SIDE * SIDE) as usize]));
        }
        layer.tiles.insert(TileKey { layer: index as i32, ..base }, tile);
    }
    let pick = |pos, reach| layer.layer_near([-1, 1], pos, 0.0, reach).map(|key| key.layer);
    assert_eq!(pick(at, 5.0), Some(1));
    assert_eq!(pick(at + Vector::new(0.0, 0.0, -4.0), 10.0), Some(2), "a later traced exact match beats the pending layer and the first traced floor");
    assert_eq!(pick(at, 4.0), Some(0));
    assert_eq!(pick(at + Vector::new(0.0, 0.0, -2.0), 5.0), Some(2));
    assert_eq!(pick(at + Vector::new(-10.0, 0.0, 0.0), 1.0), Some(1));
}

#[test]
#[ignore = "CPU throughput probe, run explicitly with --ignored --nocapture"]
fn liquid_feed_throughput() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let mut layer = LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..Default::default() };
    let mut frame = LayerFrame::default();
    let level = Level { collision: None, origin: Vec3::ZERO, now: 1.0 };
    for wall in [false, true] {
        layer.reset(&mut commands, 128);
        let feeds: Vec<_> = (0..4096).map(|i| {
            let x = (i * 13 % 599) as f32 - 300.0;
            let y = (i * 71 % 613) as f32 - 300.0;
            let (at, normal) = if wall {
                (Vector::new(x, 21.0, y), Vector::new(0.0, -1.0, 0.0))
            } else {
                (Vector::new(x, y, 0.0), Vector::new(0.0, 0.0, 1.0))
            };
            Feeding { at, radius: 5.0, kind: FluidType::Blood, feed: Feed::Hold(0.3), burning: false, normal }
        }).collect();
        layer.frame(&feeds, level, 1, &mut commands, &mut frame);
        for tile in layer.tiles.values_mut() {
            tile.span = Some([0.0; 2]);
            tile.floors = Some(Arc::new(vec![0.0; (SIDE * SIDE) as usize]));
        }
        let mut samples = [0; 51];
        for sample in &mut samples {
            let start = std::time::Instant::now();
            layer.frame(std::hint::black_box(&feeds), level, 1, &mut commands, &mut frame);
            *sample = start.elapsed().as_micros();
        }
        samples.sort_unstable();
        eprintln!("wall={wall} sources={} median={} us p95={} us", frame.sources.len(), samples[25], samples[48]);
    }
}

#[test]
fn a_floor_feed_makes_floor_tiles_and_others_plane_tiles() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 16);
    let level = Level { collision: None, origin: Vec3::ZERO, now: 0.0 };
    let drop = Feeding { at: Vector::new(10.0, 10.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    layer.frame(&[drop], level, 0, &mut commands, &mut frame);
    assert!(layer.tiles.contains_key(&TileKey { x: 0, y: 0, layer: 0 }) && layer.planes.is_empty());
    let floors = layer.tiles.len();
    let splat = Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop };
    let adjacent = Feeding { at: Vector::new(10.0, 51.2, 100.0), ..splat };
    layer.frame(&[splat, adjacent], level, 0, &mut commands, &mut frame);
    let key = PlaneKey { yaw: 48, pitch: 0, offset: -25, u: 0, v: 0 };
    assert_eq!((layer.tiles.len(), layer.planes.contains_key(&key)), (floors, true));
    assert_eq!(frame.slots[layer.planes[&key].slot as usize].sources, 2, "the second hit finds the wall created earlier this frame");
    let planes = layer.planes.len();
    layer.frame(&[adjacent], level, 0, &mut commands, &mut frame);
    assert_eq!(frame.slots[layer.planes[&key].slot as usize].sources, 1);
    assert_eq!(layer.planes.len(), planes, "a hit a step off the plane joins its tiles");
    assert!(matches!(layer.routes[0], Some((_, Route::Wall(_, _)))));
    let changed = Feeding { feed: Feed::Hold(0.7), radius: 4.0, ..adjacent };
    layer.frame(&[changed], level, 1, &mut commands, &mut frame);
    assert_eq!(frame.route_stats, [0, 1, 0, 0]);
    let cached = frame.sources.clone();
    layer.frame(&[splat, changed], level, 1, &mut commands, &mut frame);
    assert_eq!(frame.route_stats, [0, 1, 1, 0], "the existing wall feed shifted right");
    layer.frame(&[changed], level, 1, &mut commands, &mut frame);
    assert_eq!(frame.route_stats, [0, 1, 0, 0], "the surviving wall feed shifted left");
    assert_eq!(frame.sources, cached);
    layer.routes.clear();
    layer.frame(&[changed], level, 1, &mut commands, &mut frame);
    assert_eq!(frame.sources, cached);
    let ceiling = Feeding { at: Vector::new(10.0, 20.0, 300.0), normal: Vector::new(0.0, 0.0, -1.0), ..drop };
    layer.frame(&[ceiling], level, 0, &mut commands, &mut frame);
    assert!(layer.planes.contains_key(&PlaneKey { yaw: 0, pitch: -9, offset: -150, u: 0, v: 0 }));
    assert_eq!(layer.tiles.len(), floors, "a ceiling is no floor");
}

#[test]
fn a_source_carries_the_height_and_slope_of_the_ground_it_lies_on() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 16);
    let level = Level { collision: None, origin: Vec3::new(1.0, 2.0, 3.0), now: 0.0 };
    let drop = Feeding { at: Vector::new(10.0, 10.0, 6.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    layer.frame(&[drop], level, 0, &mut commands, &mut frame);
    assert_eq!((frame.sources.len(), frame.sources[0].z, frame.sources[0].grade_x, frame.sources[0].grade_y), (1, 8.0, 0.0, 0.0), "flat ground at the floors' height");
    let tilt = 30_f32.to_radians();
    layer.frame(&[Feeding { normal: Vector::new(tilt.sin(), 0.0, tilt.cos()), ..drop }], level, 0, &mut commands, &mut frame);
    let slope = frame.sources[0];
    assert!((slope.grade_x + tilt.tan() * TEXEL).abs() < 1e-5 && slope.grade_y == 0.0, "the ground falls along x: {slope:?}");
    layer.frame(&[Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop }], level, 0, &mut commands, &mut frame);
    let wall = frame.sources[0];
    assert!((wall.z + 53.0).abs() < 1e-4 && (wall.grade_x, wall.grade_y) == (0.0, 0.0), "a plane tile's plane, shifted like its floors: {wall:?}");
}

#[test]
fn floor_sources_are_rebuilt_across_tile_edges_without_accumulating() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let mut layer = LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..Default::default() };
    let mut frame = LayerFrame::default();
    layer.reset(&mut commands, 8);
    let level = Level { collision: None, origin: Vec3::ZERO, now: 1.0 };
    let edge = Feeding { at: Vector::new(-1.0, 128.0, 0.0), radius: 5.0, kind: FluidType::Blood, feed: Feed::Hold(0.3), burning: true, normal: Vector::new(0.0, 0.0, 1.0) };
    layer.frame(&[edge], level, 1, &mut commands, &mut frame);
    assert_eq!(layer.tiles.len(), 2);
    for tile in layer.tiles.values_mut() {
        tile.span = Some([0.0; 2]);
        tile.floors = Some(Arc::new(vec![0.0; (SIDE * SIDE) as usize]));
    }
    for count in [2, 1, 0] {
        layer.frame(&[edge, edge][..count], level, 1, &mut commands, &mut frame);
        assert_eq!(frame.sources.len(), count * 2);
        for tile in layer.tiles.values() {
            assert_eq!(frame.slots[tile.slot as usize].sources as usize, count);
        }
    }
}

#[test]
fn a_full_layer_gives_a_slot_again_once_a_tile_idles() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 1);
    let at = |now: f32| Level { collision: None, origin: Vec3::ZERO, now };
    let near = Feeding { at: Vector::new(128.0, 128.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    let far = Feeding { at: Vector::new(128.0 + 10.0 * TILE, 128.0, 0.0), ..near };
    let (near_key, far_key) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 10, y: 0, layer: 0 });
    layer.frame(&[near], at(0.0), 0, &mut commands, &mut frame);
    layer.frame(&[far, near, far], at(0.5), 0, &mut commands, &mut frame);
    assert!(layer.no_room && layer.tiles.contains_key(&near_key) && !layer.tiles.contains_key(&far_key));
    layer.frame(&[far], at(2.0), 0, &mut commands, &mut frame);
    assert_eq!(frame.route_stats[3], 1);
    assert!(!layer.no_room && layer.tiles.contains_key(&far_key) && !layer.tiles.contains_key(&near_key));
}

#[test]
fn a_disc_touches_the_tiles_it_overlaps() {
    assert_eq!(touched(Vector::new(10.0, 10.0, 0.0), 5.0).count(), 1);
    let columns: Vec<[i32; 2]> = touched(Vector::new(2.0, 250.0, 0.0), 20.0).collect();
    assert_eq!(columns.len(), 4);
    assert!(columns.contains(&[-1, 1]));
}

#[test]
fn steps_follow_the_clock_and_stop_at_the_most() {
    let mut layer = LiquidLayer::default();
    assert_eq!(layer.steps(0.01, 0.02, 4), 0);
    assert_eq!(layer.steps(0.015, 0.02, 4), 1);
    assert_eq!(layer.steps(1.0, 0.02, 4), 4);
    assert_eq!(layer.steps(0.0, 0.02, 4), 0, "a long frame's steps are not owed later");
    assert_eq!((capacity(0), capacity(6), capacity(10)), (4, 40, 64));
}

#[test]
fn the_shader_knows_the_reach_layout() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    let names = ["EMIT_FROM", "MOST_EMITS", "LOAD_FROM", "MOST_CARRIERS", "LOAD_WORDS", "TAG_AT"];
    assert_eq!(names.map(|name| shader_const(layer, name) as u32), [EMIT_FROM, MOST_EMITS, LOAD_FROM, MOST_CARRIERS, LOAD_WORDS, TAG_AT]);
    assert_eq!(shader_const(layer, "LOAD_SCALE") as f32, LOAD_SCALE);
}

#[test]
fn a_readback_splits_into_reach_words_probes_and_emit_records() {
    let mut layer = LiquidLayer::default();
    let mut words = vec![0; REACH_WORDS as usize];
    words[3] = WET;
    words[(MOST_SLOTS + PROBE_WORDS) as usize] = 7;
    let ring = (EMIT_FROM + 1) as usize;
    words[EMIT_FROM as usize] = 2;
    words[ring..ring + 9].copy_from_slice(&[5, 130, 1, 2, 6, 131, 3, 4, 99]);
    words[TAG_AT as usize] = 1;
    layer.take_readback(&words);
    assert_eq!((layer.reached.len(), layer.reached[3]), (MOST_SLOTS as usize, WET));
    assert_eq!(layer.probed, vec![(1, [7, 0, 0, 0])]);
    assert_eq!(layer.emitted, vec![[5, 130, 1, 2], [6, 131, 3, 4]], "only the counted records");
    layer.emitted.clear();
    words[EMIT_FROM as usize] = 1000;
    words[TAG_AT as usize] = 2;
    layer.take_readback(&words);
    assert_eq!(layer.emitted.len(), MOST_EMITS as usize, "a counter past the ring reads the whole ring");
}

#[test]
fn a_readback_takes_the_loads_once_per_tag() {
    let mut layer = LiquidLayer::default();
    let mut words = vec![0; REACH_WORDS as usize];
    let blood = 3.5_f32.to_bits();
    let load = |slot: u32| (LOAD_FROM + slot * LOAD_WORDS) as usize;
    words[load(2)..load(2) + 2].copy_from_slice(&[512, blood]);
    words[load(MOST_CARRIERS - 1)..load(MOST_CARRIERS)].copy_from_slice(&[64, blood]);
    words[load(5) + 1] = blood;
    words[TAG_AT as usize] = 7;
    layer.take_readback(&words);
    assert_eq!(layer.taken, vec![(2, 2.0, 3.5), (MOST_CARRIERS - 1, 0.25, 3.5)], "a slot that took nothing is left out");
    layer.taken.clear();
    words[3] = WET;
    words[(MOST_SLOTS + PROBE_WORDS) as usize] = 7;
    layer.take_readback(&words);
    assert!(layer.taken.is_empty() && layer.probed.is_empty() && layer.reached.iter().all(|&word| word == 0), "a readback with the tag already taken is dropped whole");
    words[TAG_AT as usize] = 8;
    layer.take_readback(&words);
    assert_eq!((layer.taken.len(), layer.reached[3], layer.probed.len()), (2, WET, 1));
}

#[test]
fn plane_slots_carry_their_pull_and_traced_plane_tiles_are_handed_out() {
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    let mut images = Assets::<Image>::default();
    let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
    layer.reset(&mut commands, 32);
    let level = Level { collision: None, origin: Vec3::new(1.0, 2.0, 3.0), now: 0.0 };
    let drop = Feeding { at: Vector::new(10.0, 10.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    let tilted = Vector::new(0.0, -(PITCH_STEP * 2.0).cos(), (PITCH_STEP * 2.0).sin());
    let hits = [drop, Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop }, Feeding { at: Vector::new(10.0, 20.0, 300.0), normal: Vector::new(0.0, 0.0, -1.0), ..drop }, Feeding { at: Vector::new(500.0, 50.0, 100.0), normal: tilted, ..drop }];
    layer.frame(&hits, level, 0, &mut commands, &mut frame);
    assert!(layer.tiles.values().all(|tile| (frame.slots[tile.slot as usize].plane, frame.slots[tile.slot as usize].down) == (0, 0.0)));
    let pulls: Vec<(i32, u32, f32)> = layer.planes.iter().map(|(key, tile)| (key.pitch, frame.slots[tile.slot as usize].plane, frame.slots[tile.slot as usize].down)).collect();
    for pitch in [0, -9, 2] {
        let want = if pitch == CEILING { 0.0 } else { (pitch as f32 * PITCH_STEP).cos() };
        assert!(pulls.iter().any(|&(at, plane, down)| at == pitch && plane == 1 && (down - want).abs() < 1e-5), "pitch {pitch}: {pulls:?}");
    }
    assert_eq!(layer.plane_tiles(level.origin).count(), 0, "no tile is handed out before its trace lands");
    let (&key, tile) = layer.planes.iter_mut().find(|(key, _)| key.pitch == 0).expect("a wall tile");
    tile.floors = Some(Arc::new(Vec::new()));
    let slot = tile.slot;
    let tiles: Vec<PlaneTile> = layer.plane_tiles(level.origin).collect();
    assert_eq!(tiles, vec![PlaneTile { corner: key.corner(), along: key.along(), across: key.across(), normal: key.normal(), shift: key.shift(level.origin), slot }]);
    assert!(tiles[0].across.z > 0.99, "texel y runs up a wall");
}
