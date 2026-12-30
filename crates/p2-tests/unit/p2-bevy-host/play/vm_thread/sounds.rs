use super::*;
use p2_assets::poly_flags;
use p2_test_package::{PackageBuilder, PropertyType, compact};
use p2_unreal::{ESoundOcclusion, PlayerView, Value};

#[test]
fn a_song_missing_from_the_music_folder_is_found_on_an_ogg_search_path() {
    let root = std::env::temp_dir().join(format!("p2-song-path-{}", std::process::id()));
    let (system, music, extra) = (root.join("System"), root.join("Music"), root.join("ExtraMusic"));
    for dir in [&system, &music, &extra] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(music.join("Here.ogg"), b"").unwrap();
    std::fs::write(extra.join("Away.ogg"), b"").unwrap();
    std::fs::write(extra.join("Package.u"), b"").unwrap();
    let loader = Loader::new(&system, &[r"..\ExtraMusic\*.ogg".to_owned(), r"..\ExtraMusic\*.u".to_owned()]).unwrap();
    assert_eq!(song_path(&music, &loader, "Here"), Some(music.join("Here.ogg")));
    assert_eq!(song_path(&music, &loader, "away.ogg").and_then(|path| path.file_name().map(|name| name.to_ascii_lowercase())), Some("away.ogg".into()));
    assert_eq!(song_path(&music, &loader, "Package"), None);
    assert_eq!(song_path(&music, &loader, "Nowhere"), None);
}

const ROOMS: &str = "Rooms";
const LISTENER_ZONE: u8 = 1;
const FAR_ZONE: u8 = 2;
const UNJOINED_ZONE: u8 = 0;
const SOUND_RADIUS: f32 = 10.0;
const RAW_REACH: f32 = SOUND_RADIUS * AUDIO_MAX_RADIUS_MULTIPLIER;
const ONE_PORTAL_REACH: f32 = 850.0;
const OPEN_LANE: Vector = Vector::new(-100.0, 50.0, 0.0);
const WALLED_LANE: Vector = Vector::new(-100.0, -50.0, 0.0);

fn put_ints(out: &mut Vec<u8>, values: &[i32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn put_floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn put_compacts(out: &mut Vec<u8>, values: &[i32]) {
    for &value in values {
        compact(out, value);
    }
}

fn rooms_model() -> Vec<u8> {
    const PRIMITIVE_SIZE: usize = 41;
    const UNREAD_NODE_BYTES: usize = 32;
    const NOT_CSG: u8 = 0x01;
    const NONE: i32 = -1;
    const EMPTY: i32 = 0;
    let portal = ([1.0, 0.0, 0.0, 0.0], NOT_CSG, [NONE, 1], [LISTENER_ZONE, FAR_ZONE]);
    let wall = [
        ([-1.0, 0.0, 0.0, -10.0], 0, [2, NONE], [FAR_ZONE; 2]),
        ([1.0, 0.0, 0.0, 20.0], 0, [3, NONE], [FAR_ZONE; 2]),
        ([0.0, 1.0, 0.0, 0.0], 0, [NONE; 2], [FAR_ZONE; 2]),
    ];

    let mut out = vec![0; PRIMITIVE_SIZE];
    for _vectors_then_points in 0..2 {
        compact(&mut out, 1);
        put_floats(&mut out, &[0.0; 3]);
    }
    compact(&mut out, 1 + wall.len() as i32);
    for (plane, flags, [back, front], zones) in std::iter::once(portal).chain(wall) {
        put_floats(&mut out, &plane);
        put_ints(&mut out, &[EMPTY]);
        out.push(flags);
        let (vert_pool, surface, coplanar, collision_bound, render_bound) = (0, 0, NONE, NONE, NONE);
        put_compacts(&mut out, &[vert_pool, surface, back, front, coplanar, collision_bound, render_bound]);
        out.extend([0; UNREAD_NODE_BYTES]);
        out.extend(zones);
        let num_vertices = 0;
        out.push(num_vertices);
        let (leaves, section, first_vertex, light_map) = ([NONE; 2], NONE, 0, NONE);
        put_ints(&mut out, &[leaves[0], leaves[1], section, first_vertex, light_map]);
    }

    let (surfaces, material) = (1, 0);
    put_compacts(&mut out, &[surfaces, material]);
    out.extend(poly_flags::PORTAL.to_le_bytes());
    let (base, normal, texture_u, texture_v, brush_poly, actor) = (0, 0, 0, 0, NONE, 0);
    put_compacts(&mut out, &[base, normal, texture_u, texture_v, brush_poly, actor]);
    let (plane, light_map_scale) = ([0.0; 4], [0.0]);
    put_floats(&mut out, &plane);
    put_floats(&mut out, &light_map_scale);

    let (verts, shared_sides, zones) = (EMPTY, 0, i32::from(FAR_ZONE) + 1);
    compact(&mut out, verts);
    put_ints(&mut out, &[shared_sides, zones]);
    for _zone in 0..zones {
        let (actor, connectivity, visibility, last_render_time) = (0, EMPTY, EMPTY, 0.0);
        compact(&mut out, actor);
        put_ints(&mut out, &[connectivity, visibility]);
        put_floats(&mut out, &[last_render_time]);
    }
    let (polys, bounds, leaf_hulls, leaves, lights) = (0, EMPTY, EMPTY, EMPTY, EMPTY);
    put_compacts(&mut out, &[polys, bounds, leaf_hulls, leaves, lights]);
    let (root_outside, linked) = (1, 0);
    put_ints(&mut out, &[root_outside, linked]);
    let (sections, light_maps, light_map_textures) = (EMPTY, EMPTY, EMPTY);
    put_compacts(&mut out, &[sections, light_maps, light_map_textures]);
    out
}

fn rooms_level(model: i32) -> Vec<u8> {
    const EMPTY: i32 = 0;
    let mut out = Vec::new();
    let (actors, max_actors) = (EMPTY, EMPTY);
    put_ints(&mut out, &[actors, max_actors]);
    let (protocol, host, map, portal, options) = (EMPTY, EMPTY, EMPTY, EMPTY, EMPTY);
    put_compacts(&mut out, &[protocol, host, map, portal, options]);
    let (port, valid) = (0, 1);
    put_ints(&mut out, &[port, valid]);
    compact(&mut out, model);
    let time_seconds = 0.0;
    put_floats(&mut out, &[time_seconds]);
    let (first_deleted, text_blocks, travel_info) = (0, [0; 16], EMPTY);
    compact(&mut out, first_deleted);
    put_compacts(&mut out, &text_blocks);
    compact(&mut out, travel_info);
    out
}

struct Rooms {
    sim: Simulation,
    pawn: ObjectId,
    hum: ObjectId,
}

impl Rooms {
    fn new(tag: &str) -> Self {
        use classes::Actor;
        let mut package = PackageBuilder::new(ROOMS);
        let model_class = package.class("Model", None);
        let model = package.object(model_class, "RoomsModel");
        package.native_data(model, rooms_model());
        let level_class = package.class("Level", None);
        let level = package.object(level_class, "RoomsLevel");
        package.native_data(level, rooms_level(model));
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let region = package.struct_type("PointRegion");
        for (member, ty) in [("Zone", PropertyType::Object), ("iLeaf", PropertyType::Int), ("ZoneNumber", PropertyType::Byte)] {
            package.property(region, member, ty, 0);
        }
        let actor_name = Actor::Location.class().name;
        let actor = package.class(actor_name, None);
        for (name, ty) in [
            (Actor::Location.declared().name, PropertyType::Struct(vector)),
            (Actor::Region.declared().name, PropertyType::Struct(region)),
            (Actor::Owner.declared().name, PropertyType::Object),
            (Actor::AmbientSound.declared().name, PropertyType::Object),
            (Actor::SoundRadius.declared().name, PropertyType::Float),
            (Actor::SoundOcclusion.declared().name, PropertyType::Byte),
        ] {
            package.property(actor, name, ty, 0);
        }
        let info = package.class(classes::LevelInfo::Game.class().name, Some(actor));
        package.object(info, "MapLevel");
        let game_name = classes::GameInfo::bGameHighDetail.class().name;
        package.class(game_name, Some(actor));
        let dir = package.write_to_temp(tag).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        let map = loader.load(ROOMS).unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let game = vm.find_class(ROOMS, game_name).unwrap();
        let errors = vm.begin_play(map, game, "").unwrap();
        assert!(errors.is_empty(), "{errors:?}");

        for (lane, clear) in [(OPEN_LANE, true), (WALLED_LANE, false)] {
            let far = lane + Vector::new(ONE_PORTAL_REACH, 0.0, 0.0);
            assert_eq!([lane, far].map(|point| vm.zone_number(point)), [LISTENER_ZONE, FAR_ZONE]);
            assert_eq!(vm.is_audible_at(far, lane, None, ESoundOcclusion::Default), clear);
        }
        assert_eq!(vm.zone_hops_between(LISTENER_ZONE, FAR_ZONE), 1);

        let class = vm.find_class(ROOMS, actor_name).unwrap();
        let pawn = vm.new_object(class, None);
        let hum = vm.stub("Fixture.Hum", "Sound");
        Self { sim: Simulation::new(vm, None, PathBuf::new()), pawn, hum }
    }

    fn ambients<const N: usize>(&mut self, listener: Vector, distances: [f32; N]) -> [ObjectId; N] {
        use classes::Actor;
        distances.map(|distance| {
            let vm = &mut self.sim.vm;
            let class = vm.find_class(ROOMS, Actor::Location.class().name).unwrap();
            let actor = vm.new_object(class, None);
            assert!(vm.store.set(actor, Actor::Location, Value::Vector(listener + Vector::new(distance, 0.0, 0.0))));
            assert!(vm.store.set(actor, Actor::AmbientSound, Value::Object(Some(self.hum))));
            assert!(vm.store.set(actor, Actor::SoundRadius, Value::Float(SOUND_RADIUS)));
            self.store_zone(actor, FAR_ZONE);
            actor
        })
    }

    fn store_zone(&mut self, actor: ObjectId, zone: u8) {
        let region = Value::Struct(vec![Value::Object(None), Value::Int(-1), Value::Byte(zone)]);
        assert!(self.sim.vm.store.set(actor, classes::Actor::Region, region));
        assert_eq!(self.sim.vm.zone_number_of(actor), zone);
    }

    fn listen(&mut self, listener: Vector) {
        self.sim.view = Some(PlayerView { actor: Some(self.pawn), location: listener, rotation: Default::default(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
    }

    fn read(&mut self, listener: Vector, sounding: &[ObjectId]) -> AudioFrame {
        self.listen(listener);
        let mut frame = AudioFrame::default();
        self.sim.read_audio(&mut frame, &MusicFrame::default(), sounding);
        frame
    }

    fn listed(&mut self, listener: Vector) -> Vec<ObjectId> {
        let frame = self.read(listener, &[]);
        let mut actors: Vec<_> = frame.ambients.iter().map(|&(actor, ..)| actor).collect();
        actors.sort_unstable();
        actors
    }
}

fn around(reach: f32) -> [f32; 3] {
    [reach - 1.0, reach, reach + 1.0]
}

#[test]
fn an_audible_ambient_across_a_portal_starts_up_to_its_full_reach() {
    let mut rooms = Rooms::new("ambient-audible");
    let [inside, boundary, _] = rooms.ambients(OPEN_LANE, around(RAW_REACH));
    assert_eq!(rooms.listed(OPEN_LANE), [inside, boundary]);
}

#[test]
fn a_hidden_ambient_across_a_portal_starts_up_to_the_zone_reach() {
    let mut rooms = Rooms::new("ambient-hidden");
    let [inside, boundary, _] = rooms.ambients(WALLED_LANE, around(ONE_PORTAL_REACH));
    assert_eq!(rooms.listed(WALLED_LANE), [inside, boundary]);
}

#[test]
fn a_hidden_ambient_takes_its_zone_from_its_location_not_its_stored_region() {
    let mut rooms = Rooms::new("ambient-stale-region");
    let [inside, boundary, outside] = rooms.ambients(WALLED_LANE, around(ONE_PORTAL_REACH));
    for actor in [inside, boundary] {
        rooms.store_zone(actor, UNJOINED_ZONE);
    }
    rooms.store_zone(outside, LISTENER_ZONE);
    assert_eq!(rooms.listed(WALLED_LANE), [inside, boundary]);
}

#[test]
fn a_hidden_ambient_in_the_listeners_zone_keeps_its_full_reach() {
    let mut rooms = Rooms::new("ambient-same-zone");
    let listener = Vector::new(5.0, WALLED_LANE.y, 0.0);
    assert_eq!(rooms.sim.vm.zone_number(listener), FAR_ZONE);
    let [inside, boundary, _] = rooms.ambients(listener, around(RAW_REACH));
    assert_eq!(rooms.listed(listener), [inside, boundary]);
}

#[test]
fn an_ambient_switched_to_no_occlusion_gains_its_full_reach_across_a_portal() {
    let mut rooms = Rooms::new("ambient-no-occlusion");
    let actors = rooms.ambients(WALLED_LANE, around(RAW_REACH));
    assert!(rooms.listed(WALLED_LANE).is_empty());
    for actor in actors {
        assert!(rooms.sim.vm.store.set(actor, classes::Actor::SoundOcclusion, Value::Byte(ESoundOcclusion::None as u8)));
    }
    assert_eq!(rooms.listed(WALLED_LANE), actors[..2]);
}

#[test]
fn an_ambient_owned_by_the_view_target_ignores_the_hidden_reach() {
    let mut rooms = Rooms::new("ambient-attached");
    let [actor] = rooms.ambients(WALLED_LANE, [RAW_REACH - 1.0]);
    assert!(rooms.listed(WALLED_LANE).is_empty());
    assert!(rooms.sim.vm.store.set(actor, classes::Actor::Owner, Value::Object(Some(rooms.pawn))));
    assert_eq!(rooms.listed(WALLED_LANE), [actor]);
}

#[test]
fn a_hidden_ambient_out_of_reach_sends_no_sound_file_and_leaves_other_voices_muffled() {
    let mut rooms = Rooms::new("ambient-other-voice");
    let [actor] = rooms.ambients(WALLED_LANE, [ONE_PORTAL_REACH + 1.0]);
    let frame = rooms.read(WALLED_LANE, &[actor]);
    assert!(frame.ambients.is_empty());
    assert!(frame.sound_files.is_empty());
    assert_eq!(frame.muffling, [(actor, Some(p2_collision::radius_multiplier(1)))]);
}

#[test]
fn an_actor_song_gets_one_live_wall_check_before_its_first_mix() {
    let mut rooms = Rooms::new("song-occlusion");
    let [source, missing] = rooms.ambients(WALLED_LANE, [RAW_REACH + 20.0, RAW_REACH + 40.0]);
    rooms.listen(WALLED_LANE);
    let mut frame = VmFrame::default();
    for (handle, actor, data) in [(1, source, Some(Arc::from([]))), (2, missing, None), (3, source, Some(Arc::from([])))] {
        let play = MusicCommand::Play {
            handle, song: String::new(), actor: Some(actor), fade_in: 0.0, volume: 1.0, radius: ONE_PORTAL_REACH, pitch: 1.0,
            legacy: true, in_scene: false, allow_pause: true,
        };
        frame.music.commands.push((play, Some(rooms.sim.vm.store.location(actor)), data));
    }
    let photo = photo::PhotoMode::read(&mut rooms.sim.vm);
    rooms.sim.read_after_hud(&mut frame, &[], &[], photo);
    assert!(frame.audio.ambients.is_empty());
    assert_eq!(frame.audio.muffling, [(source, Some(p2_collision::radius_multiplier(1)))]);
    assert!(rooms.sim.vm.store.set(source, classes::Actor::SoundOcclusion, Value::Byte(ESoundOcclusion::None as u8)));
    assert_eq!(rooms.read(WALLED_LANE, &[]).muffling, [(source, None)]);
    assert_eq!(rooms.read(WALLED_LANE, &[source]).muffling, [(source, None)]);
    assert!(rooms.read(WALLED_LANE, &[]).muffling.is_empty());
}
