use super::*;
use crate::isolated::SILENT_WAV;
use crate::play::tests::{silent_song, stereo_silence};
use bevy::ecs::{system::SystemState, world::World};
use p2_assets::poly_flags;
use p2_particles::CollisionSound;
use p2_render_cpu::LightType;
use p2_test_package::{PackageBuilder, PropertyType, compact};
use p2_unreal::{ESoundOcclusion, PlayerView, Value};

const EXTRA_SONGS: &str = r"..\ExtraMusic\*.ogg";

fn song_folders() -> (p2_test_package::TestDir, [PathBuf; 3]) {
    let root = p2_test_package::TestDir::new("songs");
    let folders = ["System", "Music", "ExtraMusic"].map(|name| {
        let folder = root.join(name);
        std::fs::create_dir(&folder).unwrap();
        folder
    });
    (root, folders)
}

#[test]
fn a_song_missing_from_the_music_folder_is_found_on_an_ogg_search_path() {
    let (_root, [system, music, extra]) = song_folders();
    std::fs::write(music.join("Here.ogg"), b"").unwrap();
    std::fs::write(extra.join("Away.ogg"), b"").unwrap();
    std::fs::write(extra.join("Package.u"), b"").unwrap();
    let loader = Loader::new(&system, &[EXTRA_SONGS.to_owned(), r"..\ExtraMusic\*.u".to_owned()]).unwrap();
    assert_eq!(song_path(&music, &loader, "Here"), Some(music.join("Here.ogg")));
    assert_eq!(song_path(&music, &loader, "away.ogg").and_then(|path| path.file_name().map(|name| name.to_ascii_lowercase())), Some("away.ogg".into()));
    assert_eq!(song_path(&music, &loader, "Package"), None);
    assert_eq!(song_path(&music, &loader, "Nowhere"), None);
}

#[test]
fn a_song_reader_opens_each_song_once_and_keeps_its_failures() {
    let (_root, [system, music, extra]) = song_folders();
    let (town, broken, gone, missing) = (music.join("Town.ogg"), music.join("Broken.ogg"), extra.join("Gone.ogg"), music.join("Missing.ogg"));
    for path in [&town, &gone, &extra.join("Away.ogg")] {
        std::fs::write(path, SILENT_WAV).unwrap();
    }
    std::fs::write(music.join("Wide.ogg"), stereo_silence()).unwrap();
    std::fs::write(&broken, b"OggS and the rest of the stream").unwrap();
    let loader = Loader::new(&system, &[EXTRA_SONGS.to_owned()]).unwrap();
    std::fs::remove_file(&gone).unwrap();
    assert_eq!(song_path(&music, &loader, "Gone").and_then(|path| path.file_name().map(ToOwned::to_owned)), Some("Gone.ogg".into()), "found but unreadable");

    let mut read = song_reader(Some(music.clone()));
    let channels = ["Town", "Wide", "Away", "Broken", "Gone", "Missing"].map(|song| read(&loader, song).map(|song| song.channels.get()));
    assert_eq!(channels, [Some(1), Some(2), Some(1), None, None, None]);
    let opened = read(&loader, "Town").unwrap();
    assert_eq!(&*opened.bytes, SILENT_WAV);

    std::fs::remove_file(town).unwrap();
    for path in [broken, gone, missing] {
        std::fs::write(path, SILENT_WAV).unwrap();
    }
    assert!(Arc::ptr_eq(&read(&loader, "Town").unwrap().bytes, &opened.bytes));
    assert!(["Broken", "Gone", "Missing"].iter().all(|song| read(&loader, song).is_none()));
    let mut next_level = song_reader(Some(music));
    assert!(["Broken", "Gone", "Missing"].iter().all(|song| next_level(&loader, song).is_some()));
    assert!(next_level(&loader, "Town").is_none());
}

#[test]
fn a_song_reader_without_a_folder_refuses_songs_on_the_search_path_too() {
    let (_root, [system, music, extra]) = song_folders();
    std::fs::write(extra.join("Away.ogg"), SILENT_WAV).unwrap();
    let loader = Loader::new(&system, &[EXTRA_SONGS.to_owned()]).unwrap();
    assert!(song_reader(Some(music))(&loader, "Away").is_some());
    assert!(song_reader(None)(&loader, "Away").is_none());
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
const CLANG: &str = "Fixture.Clang";
const CRACK: &str = "Fixture.Crack";
const HUM: &str = "Fixture.Hum";
const THUD: &str = "Rooms.Thud";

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

fn put_thud(package: &mut PackageBuilder) {
    let class = package.class("Sound", None);
    let thud = package.object(class, "Thud");
    let file_type = package.name("WAV") as i32;
    let sound = |end_in_file: usize| {
        let mut out = Vec::new();
        compact(&mut out, file_type);
        put_ints(&mut out, &[end_in_file as i32]);
        compact(&mut out, SILENT_WAV.len() as i32);
        out.extend(SILENT_WAV);
        out
    };
    package.native_data(thud, sound(0));
    let start = package.bytes().windows(SILENT_WAV.len()).position(|bytes| bytes == SILENT_WAV).unwrap();
    package.native_data(thud, sound(start + SILENT_WAV.len()));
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
            (Actor::SoundVolume.declared().name, PropertyType::Byte),
            (Actor::LightType.declared().name, PropertyType::Byte),
            (Actor::LightBrightness.declared().name, PropertyType::Float),
        ] {
            package.property(actor, name, ty, 0);
        }
        let info = package.class(classes::LevelInfo::Game.class().name, Some(actor));
        let zone_sound = package.struct_type("ZoneSound");
        for (member, ty) in [("Sound", PropertyType::Object), ("Song", PropertyType::Str), ("Volume", PropertyType::Float), ("FadeInTime", PropertyType::Float), ("FadeOutTime", PropertyType::Float)] {
            package.property(zone_sound, member, ty, 0);
        }
        package.array_property(info, classes::ZoneInfo::ZoneSounds.declared().name, PropertyType::Struct(zone_sound), 0);
        package.property(info, Actor::SoundPitch.declared().name, PropertyType::Byte, 0);
        package.object(info, "MapLevel");
        let game_name = classes::GameInfo::bGameHighDetail.class().name;
        package.class(game_name, Some(actor));
        let emitter = package.class(classes::Emitter::Emitters.class().name, Some(actor));
        package.array_property(emitter, classes::Emitter::Emitters.declared().name, PropertyType::Object, 0);
        let particle_sound = package.struct_type("ParticleSound");
        package.property(particle_sound, "Sound", PropertyType::Object, 0);
        let particles = package.class(classes::ParticleEmitter::Sounds.class().name, None);
        package.property(particles, classes::ParticleEmitter::CollisionSound.declared().name, PropertyType::Byte, 0);
        package.array_property(particles, classes::ParticleEmitter::Sounds.declared().name, PropertyType::Struct(particle_sound), 0);
        put_thud(&mut package);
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
        let hum = vm.stub(HUM, "Sound");
        Self { sim: Simulation::new(vm, None), pawn, hum }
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
        let mut frame = VmFrame::default();
        self.sim.read_audio(&mut frame, sounding);
        frame.audio
    }

    fn make(&mut self, class: &str) -> ObjectId {
        let class = self.sim.vm.find_class(ROOMS, class).unwrap();
        self.sim.vm.new_object(class, None)
    }

    fn emitter<const N: usize>(&mut self, groups: [(CollisionSound, &[&str]); N]) -> (ObjectId, [ObjectId; N]) {
        use classes::Emitter;
        let children = groups.map(|(mode, clips)| {
            let child = self.make(classes::ParticleEmitter::Sounds.class().name);
            self.set_clips(child, mode, clips);
            child
        });
        let actor = self.make(Emitter::Emitters.class().name);
        assert!(self.sim.vm.store.set(actor, Emitter::Emitters, Value::Array(children.map(|child| Value::Object(Some(child))).into())));
        (actor, children)
    }

    fn set_clips(&mut self, child: ObjectId, mode: CollisionSound, clips: &[&str]) {
        use classes::ParticleEmitter;
        let vm = &mut self.sim.vm;
        let sounds = clips.iter().map(|clip| Value::Struct(vec![Value::Object(Some(vm.stub(clip, "Sound")))])).collect();
        assert!(vm.store.set(child, ParticleEmitter::Sounds, Value::Array(sounds)));
        assert!(vm.store.set(child, ParticleEmitter::CollisionSound, Value::Byte(mode as u8)));
    }

    fn reset_particles(&mut self, child: ObjectId) {
        self.sim.vm.call_native("SetMaxParticles", Some(child), &mut [Value::Int(3)]).unwrap();
    }

    fn sent_clips(&mut self, watched: &[ObjectId]) -> Vec<String> {
        self.listen(OPEN_LANE);
        let mut frame = VmFrame::default();
        let photo = photo::PhotoMode::read(&mut self.sim.vm);
        self.sim.read_after_hud(&mut frame, watched, &[], photo);
        let mut paths = Vec::new();
        for (path, file) in frame.audio.sound_files {
            assert_eq!(file.map(|sound| sound.data).as_deref(), (path == THUD).then_some(SILENT_WAV), "{path}");
            paths.push(path);
        }
        paths.sort_unstable();
        paths
    }

    fn listed(&mut self, listener: Vector) -> Vec<ObjectId> {
        let frame = self.read(listener, &[]);
        let mut actors: Vec<_> = frame.ambients.iter().map(|&(actor, ..)| actor).collect();
        actors.sort_unstable();
        actors
    }

    fn assert_volumes(&mut self, light: LightType, cases: &[(f32, f32)]) {
        use classes::Actor;
        self.sim.vm.add_config("System", p2_package::Ini::parse("[ALAudio.ALAudioSubsystem]\nAmbientVolume=0.5\nSoundVolume=0.5\n"));
        let [actor] = self.ambients(OPEN_LANE, [SOUND_RADIUS]);
        assert!(self.sim.vm.store.set(actor, Actor::SoundVolume, Value::Byte(102)));
        assert!(self.sim.vm.store.set(actor, Actor::LightType, Value::Byte(light as u8)));
        for &(brightness, expected) in cases {
            assert!(self.sim.vm.store.set(actor, Actor::LightBrightness, Value::Float(brightness)));
            let frame = self.read(OPEN_LANE, &[]);
            let [(heard, ambient, _)] = frame.ambients.as_slice() else { panic!("{} ambients heard", frame.ambients.len()) };
            assert_eq!(*heard, actor);
            assert!((ambient.volume - expected).abs() < 1e-6, "brightness {brightness} gave {}", ambient.volume);
            assert!((ambient.priority_volume - 0.1).abs() < 1e-6, "brightness {brightness} changed channel priority");
        }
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
fn an_ambient_that_is_not_a_light_ignores_its_brightness() {
    Rooms::new("ambient-unlit").assert_volumes(LightType::None, &[(0.0, 0.1), (64.0, 0.1), (510.0, 0.1)]);
}

#[test]
fn an_ambient_on_a_light_scales_with_its_brightness_every_tick() {
    Rooms::new("ambient-lit").assert_volumes(LightType::Steady, &[(64.0, 6.4 / 255.0), (128.0, 12.8 / 255.0), (0.0, 0.0), (510.0, 0.2), (5100.0, 1.0)]);
}

#[test]
fn spawned_emitters_send_each_enabled_collision_clip_once() {
    let mut rooms = Rooms::new("collision-clips-spawned");
    rooms.ambients(OPEN_LANE, [SOUND_RADIUS]);
    rooms.emitter([(CollisionSound::Random, &[HUM, THUD, THUD]), (CollisionSound::None, &[CRACK])]);
    rooms.emitter([(CollisionSound::LinearLocal, &[THUD, CLANG])]);
    assert_eq!(rooms.sent_clips(&[]), [CLANG, HUM, THUD]);
    rooms.emitter([(CollisionSound::LinearGlobal, &[HUM, CLANG, THUD])]);
    assert!(rooms.sent_clips(&[]).is_empty());
}

#[test]
fn the_first_watch_of_a_placed_emitter_sends_its_clips() {
    let mut rooms = Rooms::new("collision-clips-placed");
    let (actor, _) = rooms.emitter([(CollisionSound::LinearGlobal, &[THUD])]);
    rooms.sim.seen = rooms.sim.vm.object_ids().count();
    assert_eq!(rooms.sent_clips(&[actor]), [THUD]);
    assert!(rooms.sent_clips(&[actor]).is_empty());
}

#[test]
fn script_edits_send_only_the_new_enabled_collision_clips() {
    let mut rooms = Rooms::new("collision-clips-edited");
    let (actor, [loud, quiet]) = rooms.emitter([(CollisionSound::Random, &[THUD]), (CollisionSound::None, &[CRACK])]);
    assert_eq!(rooms.sent_clips(&[actor]), [THUD]);
    rooms.set_clips(loud, CollisionSound::Random, &[THUD, CLANG]);
    assert_eq!(rooms.sent_clips(&[actor]), [CLANG]);
    rooms.set_clips(quiet, CollisionSound::None, &[CRACK, HUM]);
    assert!(rooms.sent_clips(&[actor]).is_empty());
    rooms.set_clips(quiet, CollisionSound::LinearGlobal, &[CRACK, HUM]);
    assert_eq!(rooms.sent_clips(&[actor]), [CRACK, HUM]);
}

#[test]
fn a_particle_reset_sends_its_enabled_collision_clips_without_a_watched_edit() {
    let mut rooms = Rooms::new("collision-clips-reset");
    let (_, [child]) = rooms.emitter([(CollisionSound::None, &[])]);
    assert!(rooms.sent_clips(&[]).is_empty());
    rooms.set_clips(child, CollisionSound::LinearLocal, &[THUD, THUD]);
    assert!(rooms.sent_clips(&[]).is_empty());
    rooms.reset_particles(child);
    assert_eq!(rooms.sent_clips(&[]), [THUD]);
    rooms.set_clips(child, CollisionSound::None, &[CLANG]);
    rooms.reset_particles(child);
    assert!(rooms.sent_clips(&[]).is_empty());
}

#[test]
fn an_actor_song_gets_one_live_wall_check_before_its_first_mix() {
    let mut rooms = Rooms::new("song-occlusion");
    let [source, missing] = rooms.ambients(WALLED_LANE, [RAW_REACH + 20.0, RAW_REACH + 40.0]);
    rooms.listen(WALLED_LANE);
    let mut frame = VmFrame::default();
    for (handle, actor, data) in [(1, source, Some(silent_song())), (2, missing, None), (3, source, Some(silent_song()))] {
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

#[test]
fn zone_songs_override_music_gain_and_only_effects_take_the_zone_pitch() {
    const SONG: &str = "Town";
    const MUSIC_VOLUME: f32 = 0.6;
    const FADE_IN: f32 = 2.0;
    const FADE_OUT: f32 = 3.0;
    let mut rooms = Rooms::new("zone-songs");
    let (vm, hum) = (&mut rooms.sim.vm, rooms.hum);
    vm.add_config("System", p2_package::Ini::parse(&format!("[ALAudio.ALAudioSubsystem]\nMusicVolume={MUSIC_VOLUME}\nSoundVolume=0.5\n")));
    let entries = [(None, SONG, 0.3), (None, SONG, 3.0), (None, SONG, 0.0), (None, SONG, -1.0), (Some(hum), "", 0.5)]
        .map(|(sound, song, volume)| Value::Struct(vec![Value::Object(sound), Value::Str(song.into()), Value::Float(volume), Value::Float(FADE_IN), Value::Float(FADE_OUT)]));
    let level = vm.level().unwrap();
    assert_eq!(vm.zone_at(OPEN_LANE), Some(level));
    assert!(vm.store.set(level, classes::ZoneInfo::ZoneSounds, Value::Array(entries.into())));
    assert!(vm.store.set(level, classes::Actor::SoundPitch, Value::Byte(96)));
    rooms.sim.vm.options.songs = Some(Box::new(|_, song| (song == SONG).then(silent_song)));

    let heard = rooms.read(OPEN_LANE, &[]).zone_sounds.expect("the zone's entries are new");
    let played: Vec<_> = heard.iter().map(|entry| (entry.song.is_some(), entry.volume, entry.pitch)).collect();
    assert_eq!(played, [(true, 0.3, 1.0), (true, 1.0, 1.0), (true, MUSIC_VOLUME, 1.0), (true, MUSIC_VOLUME, 1.0), (false, 0.25, 1.5)]);
    assert!(heard.iter().all(|entry| (entry.fade_in, entry.fade_out) == (FADE_IN, FADE_OUT)));
}

fn tick(play: &mut PlayWorld) -> VmFrame {
    let mut world = World::new();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    let mut state = SystemState::<DrawnActors>::new(&mut world);
    let batch = TickBatch { step: 1.0 / 60.0, count: 1 };
    let job = next_job(play, state.get_mut(&mut world).unwrap(), &PlayerInput::default(), &mut InputBacklog::default(), &FrameTimes::default(), batch, HudCanvas::default());
    play.sim_mut().unwrap().run(job)
}

#[test]
fn a_song_opened_by_the_native_is_the_one_the_tick_and_the_zone_send() {
    const SONG: &str = "Town";
    let (_root, [_, music, _]) = song_folders();
    let file = music.join("Town.ogg");
    std::fs::write(&file, SILENT_WAV).unwrap();
    let mut rooms = Rooms::new("song-shared");
    rooms.listen(OPEN_LANE);
    let vm = &mut rooms.sim.vm;
    vm.options.songs = Some(song_reader(Some(music)));
    let level = vm.level().unwrap();
    let entry = Value::Struct(vec![Value::Object(None), Value::Str(SONG.into()), Value::Float(1.0), Value::Float(0.0), Value::Float(0.0)]);
    assert!(vm.store.set(level, classes::ZoneInfo::ZoneSounds, Value::Array(vec![entry])));
    let [handle, refused] = [SONG, "Missing"].map(|song| {
        let answer = vm.call_native("PlayMusic", None, &mut [Value::Str(song.into()), Value::Float(0.0), Value::Float(0.5)]).unwrap();
        let Some(Value::Int(handle)) = answer else { panic!("{song}: {answer:?}") };
        handle
    });
    assert!(handle > 0 && refused == 0, "{handle} {refused}");
    std::fs::remove_file(file).unwrap();
    let opened = vm.open_song(SONG).expect("the native's song is kept");

    let mut play = PlayWorld::with_actors([]);
    play.sim = Slot::Here(Box::new(rooms.sim));
    let frame = tick(&mut play);
    let [(MusicCommand::Play { handle: started, .. }, None, Some(sent))] = frame.music.commands.as_slice() else { panic!("{} music commands", frame.music.commands.len()) };
    assert_eq!((*started, sent.channels.get()), (handle, 1));
    let Some([zone]) = frame.audio.zone_sounds.as_deref() else { panic!("one zone song is heard") };
    let heard = zone.song.as_ref().expect("the zone song is opened");
    assert!([sent, heard].iter().all(|song| Arc::ptr_eq(&song.bytes, &opened.bytes)));
}
