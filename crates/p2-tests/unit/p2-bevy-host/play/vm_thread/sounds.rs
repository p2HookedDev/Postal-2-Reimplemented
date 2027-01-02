use super::*;
use crate::isolated::SILENT_WAV;
use crate::play::tests::{silent_song, stereo_silence};
use bevy::ecs::{system::SystemState, world::World};
use p2_assets::poly_flags;
use p2_particles::CollisionSound;
use p2_render_cpu::LightType;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType, Script, compact, token::Token};
use p2_unreal::{ESoundOcclusion, PlayerView, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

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
const DEFAULT_REACH: f32 = 8000.0;
const ONE_PORTAL_REACH: f32 = 850.0;
const OPEN_LANE: Vector = Vector::new(-100.0, 50.0, 0.0);
const WALLED_LANE: Vector = Vector::new(-100.0, -50.0, 0.0);
const FAR_SIDE: Vector = Vector::new(100.0, 50.0, 0.0);
const WALL_CORNERS: [[f32; 3]; 3] = [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, -10.0, 0.0]];
const WALL_CENTRE: Vector = Vector::new(15.0, -5.0, 0.0);
const ROOMS_MODEL: &str = "RoomsModel";
const STREET_SONG: &str = "street";
const CELLAR_SONG: &str = "cellar";
const NEW_PLAYER: &str = "NewPlayer";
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

fn put_zone_set(out: &mut Vec<u8>, zones: impl IntoIterator<Item = u8>) {
    let mut set = [0_u8; 32];
    for zone in zones {
        set[usize::from(zone / 8)] |= 1 << (zone % 8);
    }
    put_ints(out, &[set.len() as i32]);
    out.extend(set);
}

fn rooms_model(far_zone_info: i32, joins: &[[u8; 2]]) -> Vec<u8> {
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
    let origin = [0.0; 3];
    let [a, b, c] = WALL_CORNERS;
    for list in [&[origin][..], &[origin, a, b, c]] {
        compact(&mut out, list.len() as i32);
        put_floats(&mut out, list.as_flattened());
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
        let num_vertices = if flags == NOT_CSG { 0 } else { WALL_CORNERS.len() as u8 };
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

    compact(&mut out, WALL_CORNERS.len() as i32);
    for point in 1..=WALL_CORNERS.len() as i32 {
        put_compacts(&mut out, &[point, NONE]);
    }
    let (shared_sides, zones) = (0, i32::from(FAR_ZONE) + 1);
    put_ints(&mut out, &[shared_sides, zones]);
    for zone in 0..=FAR_ZONE {
        let actor = if zone == FAR_ZONE { far_zone_info } else { 0 };
        let connectivity = joins.iter().filter(|[from, _]| *from == zone).map(|&[_, to]| to).chain([zone]);
        let (visibility, last_render_time) = (0..=FAR_ZONE, 0.0);
        compact(&mut out, actor);
        put_zone_set(&mut out, connectivity);
        put_zone_set(&mut out, visibility);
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

fn put_thud(package: &mut PackageBuilder, file_type: &str, bytes: &[u8]) {
    let class = package.class("Sound", None);
    let thud = package.object(class, "Thud");
    let file_type = package.name(file_type) as i32;
    let sound = |end_in_file: usize| {
        let mut out = Vec::new();
        compact(&mut out, file_type);
        put_ints(&mut out, &[end_in_file as i32]);
        compact(&mut out, bytes.len() as i32);
        out.extend(bytes);
        out
    };
    package.native_data(thud, sound(0));
    let start = package.bytes().windows(bytes.len()).position(|part| part == bytes).unwrap();
    package.native_data(thud, sound(start + bytes.len()));
}

fn put_login(package: &mut PackageBuilder, game: i32) {
    let player = package.property(game, NEW_PLAYER, PropertyType::Object, 0);
    let login = package.function(game, "Login", FUNC_EVENT);
    for (name, ty, flags) in [
        ("Portal", PropertyType::Str, CPF_PARM),
        ("Options", PropertyType::Str, CPF_PARM),
        ("Error", PropertyType::Str, CPF_PARM | CPF_OUT_PARM),
        ("ReturnValue", PropertyType::Object, CPF_PARM | CPF_RETURN_PARM),
    ] {
        package.property(login, name, ty, flags);
    }
    package.script(login, Script::new().token(Token::Return).token(Token::InstanceVariable).object(player));
}

struct Rooms {
    sim: Simulation,
    pawn: ObjectId,
    hum: ObjectId,
    cellar: ObjectId,
}

impl Rooms {
    fn new(tag: &str) -> Self {
        Self::joined(tag, &[[LISTENER_ZONE, FAR_ZONE], [FAR_ZONE, LISTENER_ZONE]])
    }

    fn joined(tag: &str, joins: &[[u8; 2]]) -> Self {
        use classes::Actor;
        let mut package = PackageBuilder::new(ROOMS);
        let model_class = package.class("Model", None);
        let model = package.object(model_class, ROOMS_MODEL);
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
            (Actor::Brush.declared().name, PropertyType::Object),
            (Actor::DrawScale.declared().name, PropertyType::Float),
            (Actor::DrawScale3D.declared().name, PropertyType::Struct(vector)),
        ] {
            package.property(actor, name, ty, 0);
        }
        let zone_info = package.class(classes::ZoneInfo::ZoneSounds.class().name, Some(actor));
        let info = package.class(classes::LevelInfo::Game.class().name, Some(zone_info));
        let volume = package.class(classes::Volume::ZoneSounds.class().name, Some(actor));
        package.default_value(volume, Actor::DrawScale.declared().name, DefaultValue::Float(1.0));
        package.default_value(volume, Actor::DrawScale3D.declared().name, DefaultValue::Vector([1.0; 3]));
        let zone_sound = package.struct_type("ZoneSound");
        for (member, ty) in [("Sound", PropertyType::Object), ("Song", PropertyType::Str), ("Volume", PropertyType::Float), ("FadeInTime", PropertyType::Float), ("FadeOutTime", PropertyType::Float)] {
            package.property(zone_sound, member, ty, 0);
        }
        for (owner, field) in [(zone_info, classes::ZoneInfo::ZoneSounds), (volume, classes::Volume::ZoneSounds)] {
            package.array_property(owner, field.declared().name, PropertyType::Struct(zone_sound), 0);
        }
        package.property(zone_info, Actor::SoundPitch.declared().name, PropertyType::Byte, 0);
        package.property(info, classes::LevelInfo::Game.declared().name, PropertyType::Object, 0);
        let time_dilation = classes::LevelInfo::TimeDilation.declared().name;
        package.property(info, time_dilation, PropertyType::Float, 0);
        package.default_value(info, time_dilation, DefaultValue::Float(1.0));
        package.object(info, "MapLevel");
        let cellar = package.object(zone_info, "Cellar");
        package.native_data(model, rooms_model(cellar, joins));
        let game_name = classes::GameInfo::bGameHighDetail.class().name;
        let game = package.class(game_name, Some(actor));
        put_login(&mut package, game);
        let controller = package.class(classes::PlayerController::ViewTarget.class().name, Some(actor));
        package.property(controller, classes::PlayerController::ViewTarget.declared().name, PropertyType::Object, 0);
        let emitter = package.class(classes::Emitter::Emitters.class().name, Some(actor));
        package.array_property(emitter, classes::Emitter::Emitters.declared().name, PropertyType::Object, 0);
        let particle_sound = package.struct_type("ParticleSound");
        package.property(particle_sound, "Sound", PropertyType::Object, 0);
        let particles = package.class(classes::ParticleEmitter::Sounds.class().name, None);
        package.property(particles, classes::ParticleEmitter::CollisionSound.declared().name, PropertyType::Byte, 0);
        package.array_property(particles, classes::ParticleEmitter::Sounds.declared().name, PropertyType::Struct(particle_sound), 0);
        put_thud(&mut package, "WAV", SILENT_WAV);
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
        for &[from, to] in joins {
            assert_eq!(vm.zone_hops_between(from, to), 1, "zone {from} to {to}");
        }

        let class = vm.find_class(ROOMS, actor_name).unwrap();
        let pawn = vm.new_object(class, None);
        let hum = vm.stub(HUM, "Sound");
        let [level, cellar] = [OPEN_LANE, FAR_SIDE].map(|point| vm.zone_at(point).unwrap());
        assert!(Some(level) == vm.level() && cellar != level);
        let mut rooms = Self { sim: Simulation::new(vm, None), pawn, hum, cellar };
        rooms.stand(pawn, OPEN_LANE);
        rooms
    }

    fn with_two_zone_songs(tag: &str) -> Self {
        let mut rooms = Self::new(tag);
        let street = rooms.sim.vm.level().unwrap();
        rooms.set_song(street, STREET_SONG);
        rooms.set_song(rooms.cellar, CELLAR_SONG);
        rooms
    }

    fn stand(&mut self, actor: ObjectId, at: Vector) {
        let vm = &mut self.sim.vm;
        let region = Value::Struct(vec![Value::Object(vm.zone_at(at)), Value::Int(-1), Value::Byte(vm.zone_number(at))]);
        assert!(vm.store.set(actor, classes::Actor::Location, Value::Vector(at)));
        assert!(vm.store.set(actor, classes::Actor::Region, region));
    }

    fn log_in(&mut self) -> ObjectId {
        let controller = self.make(classes::PlayerController::ViewTarget.class().name);
        let vm = &mut self.sim.vm;
        let game = vm.store.read_or(vm.level().unwrap(), classes::LevelInfo::Game, None).unwrap();
        assert!(vm.store.set(game, NEW_PLAYER, Value::Object(Some(controller))));
        assert_eq!(vm.login("").unwrap(), Some((controller, None)));
        self.sim.player = Some(controller);
        controller
    }

    fn set_song(&mut self, source: ObjectId, song: &str) {
        let vm = &mut self.sim.vm;
        vm.options.songs = Some(Box::new(|_, _| Some(silent_song())));
        let entry = Value::Struct(vec![Value::Object(None), Value::Str(song.into()), Value::Float(1.0), Value::Float(0.0), Value::Float(0.0)]);
        assert!(vm.store.set(source, (classes::ZoneInfo::ZoneSounds, classes::Volume::ZoneSounds), Value::Array(vec![entry])));
    }

    fn set_effect(&mut self, source: ObjectId) {
        let entry = Value::Struct(vec![Value::Object(Some(self.hum)), Value::Str("".into()), Value::Float(1.0), Value::Float(0.0), Value::Float(0.0)]);
        assert!(self.sim.vm.store.set(source, (classes::ZoneInfo::ZoneSounds, classes::Volume::ZoneSounds), Value::Array(vec![entry])));
    }

    fn reread_after_moving(&mut self, owners: &[ObjectId]) -> (Vec<ObjectId>, AudioFrame) {
        let store = &mut self.sim.vm.store;
        for &owner in owners {
            let moved = store.location(owner) + Vector::new(0.25, 0.0, 0.0);
            assert!(store.set(owner, classes::Actor::Location, Value::Vector(moved)));
        }
        self.listen(OPEN_LANE);
        let mut frame = VmFrame::default();
        let photo = photo::PhotoMode::read(&mut self.sim.vm);
        self.sim.read_after_hud(&mut frame, &[], &[], photo);
        let reread = owners.iter().copied().filter(|owner| frame.actor_changes.iter().any(|(actor, _)| actor == owner)).collect();
        (reread, frame.audio)
    }

    fn volume_around(&mut self, point: Vector) -> ObjectId {
        let volume = self.make(classes::Volume::ZoneSounds.class().name);
        let Simulation { vm, audio, .. } = &mut self.sim;
        let brush = vm.stub(&format!("{ROOMS}.{ROOMS_MODEL}"), "Model");
        assert!(vm.store.set(volume, classes::Actor::Brush, Value::Object(Some(brush))));
        assert!(vm.store.set(volume, classes::Actor::Location, Value::Vector(point - WALL_CENTRE)));
        audio.update_volumes(vm, &[volume]);
        volume
    }

    fn changed_songs(&mut self, camera: Vector) -> Option<Vec<String>> {
        let heard = self.read(camera, &[]).zone_sounds?;
        Some(heard.into_iter().map(|entry| match entry.name {
            ZoneSoundName::Song(song) => song,
            ZoneSoundName::Sound(sound) => panic!("{sound:?} is not a song"),
        }).collect())
    }

    fn ambients<const N: usize>(&mut self, listener: Vector, distances: [f32; N]) -> [ObjectId; N] {
        use classes::Actor;
        distances.map(|distance| {
            let vm = &mut self.sim.vm;
            let class = vm.find_class(ROOMS, Actor::Location.class().name).unwrap();
            let actor = vm.new_object(class, None);
            assert!(vm.store.set(actor, Actor::Location, Value::Vector(listener + Vector::new(distance, 0.0, 0.0))));
            self.set_ambient(actor, Some(self.hum));
            self.store_zone(actor, FAR_ZONE);
            actor
        })
    }

    fn set_ambient(&mut self, source: ObjectId, sound: Option<ObjectId>) {
        assert!(self.sim.vm.store.set(source, classes::Actor::AmbientSound, Value::Object(sound)));
        self.set_radius(source, SOUND_RADIUS);
    }

    fn set_radius(&mut self, source: ObjectId, radius: f32) {
        assert!(self.sim.vm.store.set(source, classes::Actor::SoundRadius, Value::Float(radius)));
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
            assert!((ambient.candidate_volume - 0.2).abs() < 1e-6);
            assert!((ambient.priority_volume - 0.1).abs() < 1e-6, "brightness {brightness} changed channel priority");
        }
    }
}

fn around(reach: f32) -> [f32; 3] {
    [reach - 1.0, reach, reach + 1.0]
}

fn radius_and_attachment(frame: &AudioFrame) -> Vec<(ObjectId, f32, bool)> {
    let mut heard: Vec<_> = frame.ambients.iter().map(|(actor, ambient, _)| (*actor, ambient.radius, ambient.attached)).collect();
    heard.sort_unstable_by_key(|&(actor, ..)| actor);
    heard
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
fn an_owned_ambient_is_cut_at_its_launch_reach_from_the_camera_and_keeps_its_raw_radius() {
    for (radius, reach) in [(SOUND_RADIUS, RAW_REACH), (0.0, DEFAULT_REACH)] {
        let mut rooms = Rooms::new(&format!("ambient-owned-{radius}"));
        let sources = rooms.ambients(WALLED_LANE, around(reach));
        for source in sources {
            rooms.set_radius(source, radius);
            assert!(rooms.sim.vm.store.set(source, classes::Actor::Owner, Value::Object(Some(rooms.pawn))));
        }
        let frame = rooms.read(WALLED_LANE, &[]);
        assert_eq!(frame.target_location, Some(OPEN_LANE), "radius {radius}");
        assert!(frame.muffling.is_empty(), "radius {radius}");
        let [inside, boundary, _] = sources;
        assert_eq!(radius_and_attachment(&frame), [(inside, radius, true), (boundary, radius, true)], "radius {radius}");
    }
}

#[test]
fn a_view_target_without_a_sound_radius_is_cut_at_the_default_reach_from_the_camera() {
    let mut rooms = Rooms::new("ambient-view-target");
    let target = rooms.pawn;
    rooms.set_ambient(target, Some(rooms.hum));
    rooms.set_radius(target, 0.0);
    for (distance, is_heard) in around(DEFAULT_REACH).into_iter().zip([true, true, false]) {
        let at = WALLED_LANE + Vector::new(distance, 0.0, 0.0);
        rooms.stand(target, at);
        let frame = rooms.read(WALLED_LANE, &[]);
        assert_eq!(frame.target_location, Some(at));
        let expected: &[_] = if is_heard { &[(target, 0.0, true)] } else { &[] };
        assert_eq!(radius_and_attachment(&frame), expected, "{distance} from the camera");
    }
}

#[test]
fn an_unattached_ambient_without_a_sound_radius_is_heard_only_at_the_camera() {
    let mut rooms = Rooms::new("ambient-spatial-zero");
    let sources = rooms.ambients(WALLED_LANE, [0.0, 1.0]);
    for source in sources {
        rooms.set_radius(source, 0.0);
    }
    let frame = rooms.read(WALLED_LANE, &[]);
    assert_eq!(radius_and_attachment(&frame), [(sources[0], 0.0, false)]);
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

impl Rooms {
    fn hear_thud_sent_once(&mut self, source: ObjectId) -> AmbientActor {
        let first = self.read(WALLED_LANE, &[]);
        let [(path, Some(clip))] = first.sound_files.as_slice() else { panic!("one readable clip is sent") };
        assert_eq!((path.as_str(), clip.data.as_slice()), (THUD, SILENT_WAV));
        assert!(channel_count(&Arc::from(clip.data.as_slice())).is_some(), "the clip decodes");
        let again = self.read(WALLED_LANE, &[source]);
        assert!(again.sound_files.is_empty(), "the clip is sent again");
        for frame in [&first, &again] {
            let [(heard, ambient, clip)] = frame.ambients.as_slice() else { panic!("one ambient is heard") };
            assert_eq!((*heard, &**clip), (source, THUD));
            assert!(ambient.volume > 0.0 && ambient.radius > 0.0 && !ambient.attached);
            assert_eq!(frame.muffling, [(source, Some(p2_collision::radius_multiplier(1)))]);
        }
        first.ambients[0].1
    }
}

#[test]
fn a_loaded_save_sends_a_playing_ambient_and_its_clip_afresh_once() {
    let mut rooms = Rooms::new("ambient-saved");
    let vm = &rooms.sim.vm;
    rooms.hum = vm.object_ids().find(|&object| vm.store.object(object).path == THUD).unwrap();
    let [source] = rooms.ambients(WALLED_LANE, [ONE_PORTAL_REACH - 1.0]);
    assert!(rooms.sim.vm.store.set(source, classes::Actor::SoundVolume, Value::Byte(102)));
    let before = rooms.hear_thud_sent_once(source);

    let vm = &mut rooms.sim.vm;
    assert_eq!(vm.call_native("ConsoleCommand", None, &mut [Value::Str("SaveGame 5".into())]).unwrap(), Some(Value::Str("1".into())));
    let command = vm.take_commands(|command| matches!(command, HostCommand::SaveGame { .. })).next();
    let Some(HostCommand::SaveGame { slot: 5, dir: None, save }) = command else { panic!("the save is queued without a folder") };
    let save = p2_unreal::SaveGame::decode(&save.encode().unwrap()).unwrap();

    let mut loader = Loader::new(rooms.sim.vm.loader().system_dir(), &["*.u".into()]).unwrap();
    let map = loader.load(ROOMS).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    for index in 0..=source.0 {
        vm.stub(&format!("Fixture.Shift{index}"), classes::Actor::Location.class().name);
    }
    vm.restore(map, &save).unwrap();
    let errors = vm.finish_load();
    assert!(errors.is_empty(), "{errors:?}");
    let [pawn, hum, cellar, restored] = [rooms.pawn, rooms.hum, rooms.cellar, source].map(|old| {
        let path = &rooms.sim.vm.store.object(old).path;
        vm.object_ids().find(|&object| vm.store.object(object).path == *path).unwrap()
    });
    assert_ne!(restored, source);
    let mut loaded = Rooms { sim: Simulation::new(vm, None), pawn, hum, cellar };
    let after = loaded.hear_thud_sent_once(restored);
    assert!(after == AmbientActor { sound: hum, ..before }, "the ambient keeps its place, reach, volume and pitch");
}

#[test]
fn ambient_priority_may_exceed_one_while_the_heard_volume_is_capped() {
    use classes::Actor;
    const QUARTER_BRIGHTNESS: f32 = 255.0 / 4.0;
    let mut rooms = Rooms::new("ambient-boosted");
    rooms.sim.vm.add_config("System", p2_package::Ini::parse("[ALAudio.ALAudioSubsystem]\nAmbientVolume=4\nSoundVolume=0.5\n"));
    let cases: [(&str, u8, LightType, [f32; 3]); 3] = [
        ("loud", 204, LightType::None, [3.2, 1.6, 1.0]),
        ("loud on a light", 204, LightType::Steady, [3.2, 1.6, 0.4]),
        ("quiet on a light", 51, LightType::Steady, [0.8, 0.4, 0.1]),
    ];
    let actors = rooms.ambients(OPEN_LANE, [SOUND_RADIUS; 3]);
    for (actor, (_, sound_volume, light, _)) in actors.into_iter().zip(cases) {
        let store = &mut rooms.sim.vm.store;
        assert!(store.set(actor, Actor::SoundVolume, Value::Byte(sound_volume)));
        assert!(store.set(actor, Actor::LightType, Value::Byte(light as u8)));
        assert!(store.set(actor, Actor::LightBrightness, Value::Float(QUARTER_BRIGHTNESS)));
    }
    let frame = rooms.read(OPEN_LANE, &[]);
    for (actor, (case, _, _, expected)) in actors.into_iter().zip(cases) {
        let (_, ambient, _) = frame.ambients.iter().find(|(heard, ..)| *heard == actor).expect("the ambient is in reach");
        let volumes = [ambient.candidate_volume, ambient.priority_volume, ambient.volume];
        assert!(volumes.iter().zip(expected).all(|(volume, expected)| (volume - expected).abs() < 1e-6), "{case}: {volumes:?}, not {expected:?}");
    }
}

#[test]
fn the_script_and_the_loaded_clip_use_the_same_sound_period() {
    let mut wav = SILENT_WAV.to_vec();
    wav[28..32].fill(0);
    let mut tagged = b"test".to_vec();
    tagged.extend_from_slice(&0.75f32.to_le_bytes());
    for (format, bytes, seconds) in [("WAV", wav, 4.0 / 22050.0), ("PS2", tagged, 0.75)] {
        let mut package = PackageBuilder::new(ROOMS);
        package.class("Actor", None);
        put_thud(&mut package, format, &bytes);
        let dir = p2_test_package::TestDir::new("sound-period");
        std::fs::write(dir.join(format!("{ROOMS}.u")), package.bytes()).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load(ROOMS).unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class(ROOMS, "Actor").unwrap();
        let actor = vm.new_object(class, None);
        let sound = vm.stub(THUD, "Sound");
        let duration = vm.call_native("GetSoundDuration", Some(actor), &mut [Value::Object(Some(sound))]).unwrap();
        assert_eq!(duration, Some(Value::Float(seconds)), "{format}");
        assert_eq!(vm.sound_file(THUD).unwrap().duration(), Some(seconds));
    }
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
fn pitch_stays_on_unless_the_audio_settings_disable_it() {
    let mut rooms = Rooms::new("disable-pitch");
    assert!(!rooms.read(OPEN_LANE, &[]).disable_pitch);
    for (value, disabled) in [("True", true), ("False", false)] {
        rooms.sim.vm.add_config("System", p2_package::Ini::parse(&format!("[ALAudio.ALAudioSubsystem]\nDisablePitch={value}\n")));
        assert_eq!(rooms.read(OPEN_LANE, &[]).disable_pitch, disabled, "{value}");
    }
}

#[test]
fn the_first_empty_zone_list_releases_any_music_from_the_previous_level() {
    let mut rooms = Rooms::new("zone-empty");
    assert!(rooms.read(OPEN_LANE, &[]).zone_sounds.is_some_and(|entries| entries.is_empty()));
    assert!(rooms.read(OPEN_LANE, &[]).zone_sounds.is_none());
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
        frame.audio.commands.push(AudioCommand::Music(play, Some(rooms.sim.vm.store.location(actor)), data));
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
fn a_blocked_source_follows_the_one_way_join_from_its_own_zone_to_the_listener() {
    let one_join = p2_collision::radius_multiplier(1);
    let near = WALLED_LANE;
    let far = near + Vector::new(ONE_PORTAL_REACH - 1.0, 0.0, 0.0);
    for (zone, at, listener, to_listener, to_source) in [(FAR_ZONE, far, near, one_join, 0.0), (LISTENER_ZONE, near, far, 0.0, one_join)] {
        let mut rooms = Rooms::joined("rooms-one-way", &[[FAR_ZONE, LISTENER_ZONE]]);
        let [source] = rooms.ambients(listener, [at.x - listener.x]);
        assert_eq!(rooms.sim.vm.zone_number(at), zone);
        rooms.listen(listener);
        let mut frame = VmFrame::default();
        let play = MusicCommand::Play {
            handle: 1, song: String::new(), actor: Some(source), fade_in: 0.0, volume: 1.0, radius: SOUND_RADIUS, pitch: 1.0,
            legacy: true, in_scene: false, allow_pause: true,
        };
        frame.audio.commands.push(AudioCommand::Music(play, Some(at), Some(silent_song())));
        rooms.sim.read_audio(&mut frame, &[]);

        let audio = frame.audio;
        assert_eq!(audio.muffling, [(source, Some(to_listener))], "from zone {zone}");
        assert_eq!(audio.zone_multipliers[usize::from(zone)], to_listener, "from zone {zone}");
        assert_eq!(audio.ambients.len(), usize::from(to_listener > 0.0), "from zone {zone}");
        assert_eq!(rooms.sim.vm.zone_radius_multiplier(listener, at), to_source, "a controller's hearing starts at the listener, away from zone {zone}");
    }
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
    assert_eq!(heard.iter().map(|entry| entry.entry_volume).collect::<Vec<_>>(), [0.3, 3.0, 0.0, -1.0, 0.5]);
    assert!(heard.iter().all(|entry| (entry.fade_in, entry.fade_out) == (FADE_IN, FADE_OUT)));
}

#[test]
fn the_owners_of_the_current_zone_effects_are_read_every_frame_without_a_new_list_or_a_wall_check() {
    let mut rooms = Rooms::new("zone-effect-owners");
    let street = rooms.sim.vm.level().unwrap();
    let volume = rooms.volume_around(OPEN_LANE);
    let owners = [street, volume, rooms.cellar];
    for owner in owners {
        rooms.set_effect(owner);
    }
    rooms.sim.seen = rooms.sim.vm.object_ids().count();

    let (reread, audio) = rooms.reread_after_moving(&owners);
    assert_eq!(reread, [street, volume]);
    assert_eq!(audio.zone_sounds.map(|entries| entries.len()), Some(2));
    assert!(audio.muffling.is_empty());
    for (pitch, dilation) in [(64, 1.0), (96, 1.0), (96, 0.5), (96, 0.5)] {
        let case = format!("pitch {pitch}, time at {dilation}");
        let store = &mut rooms.sim.vm.store;
        assert!(store.set(street, classes::Actor::SoundPitch, Value::Byte(pitch)));
        assert!(store.set(street, classes::LevelInfo::TimeDilation, Value::Float(dilation)));
        let (reread, audio) = rooms.reread_after_moving(&owners);
        assert_eq!(reread, [street, volume], "{case}");
        assert!(audio.zone_sounds.is_none(), "{case}: the list is sent again");
        assert!(audio.muffling.is_empty(), "{case}: an owner gets a wall check");
    }

    rooms.stand(rooms.pawn, FAR_SIDE);
    let (reread, audio) = rooms.reread_after_moving(&owners);
    assert_eq!(reread, [rooms.cellar]);
    assert_eq!(audio.zone_sounds.map(|entries| entries.len()), Some(1));
    assert!(audio.muffling.is_empty());
}

#[test]
fn a_zone_owner_is_no_longer_read_once_its_effect_becomes_a_song() {
    let mut rooms = Rooms::new("zone-song-owner");
    let street = rooms.sim.vm.level().unwrap();
    rooms.set_effect(street);
    assert_eq!(rooms.reread_after_moving(&[street]).0, [street]);
    rooms.set_song(street, STREET_SONG);
    for new_list in [true, false] {
        let (reread, audio) = rooms.reread_after_moving(&[street]);
        assert!(reread.is_empty());
        assert_eq!(audio.zone_sounds.is_some(), new_list);
    }
}

#[test]
fn a_camera_crossing_a_portal_alone_keeps_the_zone_song_of_the_view_target() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-camera");
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![STREET_SONG.to_owned()]));
    assert_eq!(rooms.changed_songs(FAR_SIDE), None);
}

#[test]
fn a_view_target_crossing_a_portal_alone_changes_the_zone_song() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-target");
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![STREET_SONG.to_owned()]));
    rooms.stand(rooms.pawn, FAR_SIDE);
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![CELLAR_SONG.to_owned()]));
}

#[test]
fn a_view_target_and_camera_crossing_a_portal_together_change_the_zone_song_once() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-together");
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![STREET_SONG.to_owned()]));
    rooms.stand(rooms.pawn, FAR_SIDE);
    assert_eq!(rooms.changed_songs(FAR_SIDE), Some(vec![CELLAR_SONG.to_owned()]));
    assert_eq!(rooms.changed_songs(FAR_SIDE), None);
}

#[test]
fn the_zone_song_comes_from_the_stored_region_of_the_view_target() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-region");
    rooms.stand(rooms.pawn, FAR_SIDE);
    assert!(rooms.sim.vm.store.set(rooms.pawn, classes::Actor::Location, Value::Vector(OPEN_LANE)));
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![CELLAR_SONG.to_owned()]));
}

#[test]
fn the_view_target_of_the_player_picks_the_zone_song_over_the_actor_of_the_view() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-controller");
    let controller = rooms.log_in();
    let target = rooms.make(classes::Actor::Location.class().name);
    rooms.stand(target, FAR_SIDE);
    for (viewed, song) in [(target, CELLAR_SONG), (rooms.pawn, STREET_SONG)] {
        assert!(rooms.sim.vm.store.set(controller, classes::PlayerController::ViewTarget, Value::Object(Some(viewed))));
        assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![song.to_owned()]));
    }
}

#[test]
fn the_controller_targets_a_room_across_a_wall_while_the_camera_still_hears_the_wall() {
    let mut rooms = Rooms::with_two_zone_songs("zone-song-wall");
    let controller = rooms.log_in();
    let [source] = rooms.ambients(WALLED_LANE, [ONE_PORTAL_REACH + 1.0]);
    let target = rooms.make(classes::Actor::Location.class().name);
    let at = rooms.sim.vm.store.location(source);
    rooms.stand(target, at);
    assert!(rooms.sim.vm.store.set(controller, classes::PlayerController::ViewTarget, Value::Object(Some(target))));
    let frame = rooms.read(WALLED_LANE, &[source]);
    assert_eq!(frame.target_location, Some(at));
    assert!(frame.ambients.is_empty());
    assert_eq!(frame.muffling, [(source, Some(p2_collision::radius_multiplier(1)))]);
    let [entry] = frame.zone_sounds.as_deref().unwrap() else { panic!("expected one zone song") };
    assert!(matches!(&entry.name, ZoneSoundName::Song(name) if name == CELLAR_SONG));
    assert_eq!(rooms.changed_songs(at), None);
    assert_eq!(rooms.listed(at), [source]);
}

#[test]
fn a_volume_song_needs_the_view_target_inside_not_the_camera() {
    const HYMN: &str = "hymn";
    let outside = OPEN_LANE + Vector::new(0.0, 0.5 - WALL_CENTRE.y, 0.0);
    let mut rooms = Rooms::new("volume-song-target");
    let volume = rooms.volume_around(OPEN_LANE);
    rooms.set_song(volume, HYMN);
    assert_eq!([OPEN_LANE, outside].map(|point| rooms.sim.vm.encompasses(volume, point)), [true, false]);
    rooms.stand(rooms.pawn, outside);
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(Vec::new()));
    assert_eq!(rooms.changed_songs(OPEN_LANE), None);
    rooms.stand(rooms.pawn, OPEN_LANE);
    assert_eq!(rooms.changed_songs(outside), Some(vec![HYMN.to_owned()]));
}

#[test]
fn a_volume_plays_its_ambient_sound_instead_of_its_song_until_the_sound_is_cleared() {
    let mut rooms = Rooms::new("volume-ambient-song");
    let volume = rooms.volume_around(OPEN_LANE);
    rooms.set_song(volume, STREET_SONG);
    rooms.set_ambient(volume, Some(rooms.hum));
    assert_eq!((rooms.changed_songs(OPEN_LANE), rooms.listed(OPEN_LANE)), (Some(Vec::new()), vec![volume]));
    assert!(rooms.sim.vm.store.set(volume, classes::Actor::SoundVolume, Value::Byte(0)));
    assert_eq!(rooms.changed_songs(OPEN_LANE), None);
    rooms.set_ambient(volume, None);
    assert_eq!((rooms.changed_songs(OPEN_LANE), rooms.listed(OPEN_LANE)), (Some(vec![STREET_SONG.to_owned()]), Vec::new()));
}

#[test]
fn a_zone_with_an_ambient_sound_is_no_point_source_and_holds_its_song_back() {
    let mut rooms = Rooms::with_two_zone_songs("zone-ambient-song");
    let street = rooms.sim.vm.level().unwrap();
    for (zone, at, song) in [(street, OPEN_LANE, STREET_SONG), (rooms.cellar, FAR_SIDE, CELLAR_SONG)] {
        rooms.stand(rooms.pawn, at);
        rooms.set_ambient(zone, Some(rooms.hum));
        assert_eq!((rooms.changed_songs(at), rooms.listed(at)), (Some(Vec::new()), Vec::new()), "{song}");
        rooms.set_ambient(zone, None);
        assert_eq!((rooms.changed_songs(at), rooms.listed(at)), (Some(vec![song.to_owned()]), Vec::new()));
    }
}

#[test]
fn a_zone_owned_by_the_view_target_plays_its_ambient_sound_attached_instead_of_its_song() {
    let mut rooms = Rooms::with_two_zone_songs("zone-ambient-attached");
    rooms.stand(rooms.pawn, FAR_SIDE);
    rooms.set_ambient(rooms.cellar, Some(rooms.hum));
    assert!(rooms.sim.vm.store.set(rooms.cellar, classes::Actor::Owner, Value::Object(Some(rooms.pawn))));
    let frame = rooms.read(FAR_SIDE, &[]);
    let heard: Vec<_> = frame.ambients.iter().map(|(actor, ambient, _)| (*actor, ambient.attached)).collect();
    assert_eq!(heard, [(rooms.cellar, true)]);
    assert!(frame.zone_sounds.is_some_and(|entries| entries.is_empty()));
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
fn changing_music_volume_in_the_same_room_does_not_restart_the_zone_fade() {
    let mut rooms = Rooms::new("zone-live-volume");
    let vm = &mut rooms.sim.vm;
    vm.add_config("System", p2_package::Ini::parse("[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n"));
    let level = vm.level().unwrap();
    let entry = Value::Struct(vec![Value::Object(None), Value::Str("Town".into()), Value::Float(0.0), Value::Float(2.0), Value::Float(0.0)]);
    assert!(vm.store.set(level, classes::ZoneInfo::ZoneSounds, Value::Array(vec![entry])));
    vm.options.songs = Some(Box::new(|_, _| Some(silent_song())));
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec!["town".to_owned()]));
    rooms.sim.vm.set_command("ini:Engine.Engine.AudioDevice MusicVolume 0.25").unwrap();
    assert_eq!(rooms.sim.vm.audio().music_volume, 0.25);
    assert_eq!(rooms.changed_songs(OPEN_LANE), None);
    let level = rooms.sim.vm.level().unwrap();
    let next = Value::Struct(vec![Value::Object(None), Value::Str("Street".into()), Value::Float(0.0), Value::Float(2.0), Value::Float(0.0)]);
    assert!(rooms.sim.vm.store.set(level, classes::ZoneInfo::ZoneSounds, Value::Array(vec![next])));
    assert_eq!(rooms.changed_songs(OPEN_LANE), Some(vec![STREET_SONG.to_owned()]));
}

#[test]
fn a_zone_can_request_a_playing_track_by_a_shorter_name_without_a_file_of_its_own() {
    let mut rooms = Rooms::new("zone-track-name");
    let level = rooms.sim.vm.level().unwrap();
    rooms.set_song(level, "TOWN");
    rooms.sim.vm.options.songs = Some(Box::new(|_, _| None));
    let frame = rooms.read(OPEN_LANE, &[]);
    let Some([entry]) = frame.zone_sounds.as_deref() else { panic!("missing zone request") };
    assert_eq!(entry.name, ZoneSoundName::Song("town".into()));
    assert!(entry.song.is_none() && entry.sound.is_none());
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
    let [
        AudioCommand::Music(MusicCommand::Play { handle: started, .. }, None, Some(sent)),
        AudioCommand::Music(MusicCommand::Defer { song: None }, None, None),
    ] = frame.audio.commands.as_slice() else { panic!("expected a start and a failed request, got {} audio commands", frame.audio.commands.len()) };
    assert_eq!((*started, sent.channels.get()), (handle, 1));
    let Some([zone]) = frame.audio.zone_sounds.as_deref() else { panic!("one zone song is heard") };
    let heard = zone.song.as_ref().expect("the zone song is opened");
    assert!([sent, heard].iter().all(|song| Arc::ptr_eq(&song.bytes, &opened.bytes)));
}

#[test]
fn a_tick_sends_music_and_effects_in_script_order_and_a_restart_drops_only_earlier_plays() {
    let mut rooms = Rooms::new("audio-order");
    rooms.listen(OPEN_LANE);
    let (vm, hum, pawn) = (&mut rooms.sim.vm, rooms.hum, rooms.pawn);
    vm.options.songs = Some(Box::new(|_, _| Some(silent_song())));
    let play_song = |vm: &mut Vm<Arc<Loader>>| {
        let answer = vm.call_native("PlayMusic", None, &mut [Value::Str("Town".into()), Value::Float(0.0), Value::Float(0.5)]).unwrap();
        let Some(Value::Int(handle)) = answer else { panic!("{answer:?}") };
        handle
    };
    let play_effect = |vm: &mut Vm<Arc<Loader>>| vm.call_native("PlayFlashbangSound", Some(pawn), &mut [Value::Object(Some(hum)), Value::Float(1.0)]).unwrap();
    let dropped = play_song(vm);
    play_effect(vm);
    vm.call_native("StopMusic", None, &mut [Value::Int(dropped), Value::Float(0.0)]).unwrap();
    vm.call_native("ConsoleCommand", None, &mut [Value::Str("SOUND_REBOOT".into())]).unwrap();
    let before = play_song(vm);
    play_effect(vm);
    let after = play_song(vm);

    let mut play = PlayWorld::with_actors([]);
    play.sim = Slot::Here(Box::new(rooms.sim));
    let audio = tick(&mut play).audio;
    assert_eq!(audio.sound_stop, Some(p2_unreal::SoundStop::All));
    let [
        AudioCommand::Music(MusicCommand::Stop { handle: stopped, .. }, ..),
        AudioCommand::Music(MusicCommand::Play { handle: first, .. }, ..),
        AudioCommand::Sound(effect, _),
        AudioCommand::Music(MusicCommand::Play { handle: last, .. }, ..),
    ] = audio.commands.as_slice() else { panic!("{} audio commands in another order", audio.commands.len()) };
    assert_eq!([*stopped, *first, *last], [dropped, before, after]);
    assert!(effect.flashbang.is_some());
}

const MUTED_SONG: &str = "Muted";
const FOUND_SONG: &str = "Town";
const MISSING_SONG: &str = "Nowhere";

struct MutedMusic {
    play: PlayWorld,
    opened: Arc<AtomicUsize>,
}

impl MutedMusic {
    fn new(tag: &str, readable: &'static [&'static str]) -> Self {
        let mut rooms = Rooms::new(tag);
        rooms.listen(OPEN_LANE);
        let vm = &mut rooms.sim.vm;
        vm.add_config("System", p2_package::Ini::parse("[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n[ALAudio.ALAudioSubsystem]\nMusicVolume=0\n"));
        let opened = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&opened);
        vm.options.songs = Some(Box::new(move |_, song| {
            count.fetch_add(usize::from(song == MUTED_SONG), Ordering::Relaxed);
            readable.contains(&song).then(silent_song)
        }));
        let mut play = PlayWorld::with_actors([]);
        play.sim = Slot::Here(Box::new(rooms.sim));
        Self { play, opened }
    }

    fn vm(&mut self) -> &mut Vm<Arc<Loader>> {
        &mut self.play.sim_mut().unwrap().vm
    }

    fn ask_while_muted(&mut self, native: &str) {
        let answer = self.vm().call_native(native, None, &mut [Value::Str(MUTED_SONG.into()), Value::Float(0.0)]).unwrap();
        assert_eq!(answer, Some(Value::Int(0)), "{native}");
    }

    fn set_volume(&mut self, volume: f32) {
        let vm = self.vm();
        vm.set_command(&format!("ini:Engine.Engine.AudioDevice MusicVolume {volume}")).unwrap();
        assert!(!vm.take_changed_configs().is_empty(), "the tick has no setting left to save");
    }

    fn tick(&mut self) -> Vec<(MusicCommand, bool)> {
        tick(&mut self.play).audio.commands.into_iter().map(|command| match command {
            AudioCommand::Music(command, _, song) => (command, song.is_some()),
            AudioCommand::Sound(played, _) => panic!("{played:?}"),
        }).collect()
    }

    fn opened(&self) -> usize {
        self.opened.load(Ordering::Relaxed)
    }
}

fn deferred(song: &str) -> MusicCommand {
    MusicCommand::Defer { song: Some(song.to_owned()) }
}

#[test]
fn a_muted_song_is_opened_once_when_music_is_turned_up_even_if_it_fails() {
    for readable in [&[] as &[&str], &[MUTED_SONG]] {
        let mut music = MutedMusic::new("deferred-open", readable);
        for native in ["PlayMusic", "PlayMusicAttenuate"] {
            music.ask_while_muted(native);
        }
        assert_eq!(music.tick(), [(deferred(MUTED_SONG), false)]);
        assert_eq!(music.opened(), 0, "a muted song stays unopened");
        for (volume, prepared) in [(0.5, !readable.is_empty()), (0.7, false)] {
            music.set_volume(volume);
            assert_eq!(music.tick(), [(MusicCommand::SetVolume { volume }, prepared)], "{readable:?}");
            assert_eq!(music.opened(), 1, "{readable:?}, volume {volume}");
        }
    }
}

#[test]
fn each_volume_rise_in_a_tick_prepares_only_the_song_deferred_before_it() {
    let mut music = MutedMusic::new("deferred-order", &[MUTED_SONG]);
    music.ask_while_muted("PlayMusic");
    for volume in [0.5, 0.0, 0.25, 0.0] {
        music.set_volume(volume);
    }
    music.ask_while_muted("PlayMusic");
    let level = |volume| MusicCommand::SetVolume { volume };
    assert_eq!(music.tick(), [
        (deferred(MUTED_SONG), false), (level(0.5), true), (level(0.0), false), (level(0.25), false), (level(0.0), false),
        (deferred(MUTED_SONG), false),
    ]);
    assert_eq!(music.opened(), 1);
    music.set_volume(0.5);
    assert_eq!(music.tick(), [(level(0.5), true)]);
}

#[test]
fn ordinary_music_and_a_restart_replace_a_deferred_song_but_attenuated_music_and_stops_do_not() {
    let song = |song: &str| Value::Str(song.into());
    let ordinary = |name| vec![song(name), Value::Float(0.0), Value::Float(0.5)];
    let attenuated = |name| [song(name)].into_iter().chain([0.0, 1.0, 0.0, 1.0, 0.5].map(Value::Float)).collect::<Vec<_>>();
    for (native, args, kept) in [
        ("PlayMusic", ordinary(FOUND_SONG), false),
        ("PlayMusic", ordinary(MISSING_SONG), false),
        ("PlayMusic", ordinary(""), false),
        ("ConsoleCommand", vec![song("SOUND_REBOOT")], false),
        ("PlayMusicAttenuate", attenuated(FOUND_SONG), true),
        ("PlayMusicAttenuate", attenuated(MISSING_SONG), true),
        ("StopAllMusic", vec![Value::Float(0.0)], true),
    ] {
        for ticks_between in [false, true] {
            let mut music = MutedMusic::new("deferred-replaced", &[MUTED_SONG, FOUND_SONG]);
            music.ask_while_muted("PlayMusic");
            if ticks_between {
                music.tick();
            }
            music.vm().call_native(native, None, &mut args.clone()).unwrap();
            if ticks_between {
                music.tick();
            }
            music.set_volume(0.5);
            let commands = music.tick();
            assert_eq!(commands.last(), Some(&(MusicCommand::SetVolume { volume: 0.5 }, kept)), "{native} {args:?}, ticks between: {ticks_between}");
            assert_eq!(music.opened(), usize::from(kept), "{native} {args:?}, ticks between: {ticks_between}");
            if native == "ConsoleCommand" {
                assert_eq!(commands.len(), 1, "the restart drops the song deferred before it");
            }
        }
    }
}

#[test]
fn a_full_stop_drops_the_deferred_songs_of_an_untaken_frame_and_a_scene_stop_keeps_their_order() {
    use p2_unreal::SoundStop::{All, Scene};
    let raised = || MusicCommand::SetVolume { volume: 0.5 };
    let cleared = || MusicCommand::Defer { song: None };
    let frame = |commands: Vec<MusicCommand>| AudioFrame { commands: commands.into_iter().map(|command| AudioCommand::Music(command, None, None)).collect(), ..Default::default() };
    for (stop, kept) in [
        (Scene, vec![deferred(MUTED_SONG), raised(), cleared(), deferred(FOUND_SONG)]),
        (All, vec![raised(), deferred(FOUND_SONG)]),
    ] {
        let mut old = frame(vec![deferred(MUTED_SONG), raised(), cleared()]);
        let mut new = AudioFrame { sound_stop: Some(stop), ..frame(vec![deferred(FOUND_SONG)]) };
        new.carry_from(&mut old);
        let carried: Vec<_> = new.commands.into_iter().map(|command| match command {
            AudioCommand::Music(command, ..) => command,
            AudioCommand::Sound(played, _) => panic!("{played:?}"),
        }).collect();
        assert_eq!(carried, kept, "{stop:?}");
    }
}
