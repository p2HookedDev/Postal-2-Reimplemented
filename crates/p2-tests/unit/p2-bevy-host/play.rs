use bevy::app::{Last, TaskPoolPlugin};
use bevy::asset::{AssetApp, AssetEvent, AssetPlugin, Handle, RenderAssetUsages};
use bevy::ecs::entity::EntityHashSet;
use bevy::ecs::prelude::{MessageReader, World};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};

use super::*;
use super::sound::distance_gain;
use crate::isolated::SILENT_WAV;

pub(super) fn silent_song() -> p2_unreal::SongData {
    p2_unreal::SongData { bytes: Arc::from(SILENT_WAV), channels: std::num::NonZeroU16::MIN }
}

pub(super) fn stereo_silence() -> Vec<u8> {
    const CHANNELS: usize = 22;
    const BYTE_RATE: usize = 28;
    const BLOCK_ALIGN: usize = 32;
    let mut wav = SILENT_WAV.to_vec();
    wav[CHANNELS..][..2].copy_from_slice(&2u16.to_le_bytes());
    wav[BYTE_RATE..][..4].copy_from_slice(&44_100u32.to_le_bytes());
    wav[BLOCK_ALIGN..][..2].copy_from_slice(&2u16.to_le_bytes());
    wav
}

#[test]
fn gain_is_full_inside_the_radius_then_inverse() {
    assert_eq!(distance_gain(0.0, 200.0, 0.9), 1.0);
    assert_eq!(distance_gain(200.0, 200.0, 0.9), 1.0);
    assert!((distance_gain(400.0, 200.0, 0.9) - 1.0 / 1.9).abs() < 1e-6);
    for (distance, rolloff) in [(0.0, 1.0), (1.0, 1.0), (300.0, 1.0), (1.0, 0.5), (5.0, 0.5), (1.0, 2.0)] {
        assert!((0.0..=1.0).contains(&distance_gain(distance, -5.0, rolloff)), "{distance} {rolloff}");
    }
}

#[test]
fn a_skip_drops_the_scene_sounds_an_untaken_frame_still_holds() {
    let sound = |in_scene| {
        let played = PlayedSound { actor: None, sound: String::new(), slot: 0, volume: 1.0, radius: 1.0, pitch: 1.0, attenuate: false, no_override: false, allow_pause: true, occlusion: p2_unreal::ESoundOcclusion::Default, flashbang: None, location: None, max_priority: false, in_scene, place: p2_unreal::SoundPlace::FollowsActor };
        AudioCommand::Sound(played, None)
    };
    let mut old = AudioFrame { commands: vec![sound(true), sound(false)], ..Default::default() };
    let mut new = AudioFrame { commands: vec![sound(true)], sound_stop: Some(p2_unreal::SoundStop::Scene), ..Default::default() };
    new.carry_from(&mut old);
    let in_scene: Vec<_> = new.commands.iter().map(|command| matches!(command, AudioCommand::Sound(played, _) if played.in_scene)).collect();
    assert_eq!(in_scene, [false, true]);
    assert_eq!(new.sound_stop, Some(p2_unreal::SoundStop::Scene));
    let mut restarted = AudioFrame { sound_stop: Some(p2_unreal::SoundStop::All), ..Default::default() };
    restarted.carry_from(&mut new);
    assert!(restarted.commands.is_empty());
    assert_eq!(restarted.sound_stop, Some(p2_unreal::SoundStop::All));
}

#[test]
fn a_stop_drops_the_covered_songs_of_an_untaken_frame_and_keeps_its_music_controls_in_order() {
    use p2_unreal::SoundStop::{All, Scene};
    let song = |handle, in_scene| MusicCommand::Play {
        handle, song: String::new(), actor: None, fade_in: 0.0, volume: 1.0, radius: 0.0, pitch: 1.0, legacy: true, in_scene, allow_pause: true,
    };
    let stop_song = || MusicCommand::Stop { handle: 1, fade_out: 0.0 };
    let set_volume = || MusicCommand::SetVolume { volume: 0.5 };
    let stop_all = || MusicCommand::StopAll { fade_out: 0.0 };
    for (stop, kept) in [
        (Scene, vec![stop_song(), song(2, false), set_volume(), stop_all(), song(4, true)]),
        (All, vec![stop_song(), set_volume(), stop_all(), song(4, true)]),
    ] {
        let frame = |commands: Vec<MusicCommand>| AudioFrame { commands: commands.into_iter().map(|command| AudioCommand::Music(command, None, None)).collect(), ..Default::default() };
        let mut old = frame(vec![song(1, true), stop_song(), song(2, false), set_volume(), song(3, true), stop_all()]);
        let mut new = AudioFrame { sound_stop: Some(stop), ..frame(vec![song(4, true)]) };
        new.carry_from(&mut old);
        let carried: Vec<_> = new.commands.into_iter().map(|command| match command {
            AudioCommand::Music(command, ..) => command,
            AudioCommand::Sound(played, _) => panic!("{played:?}"),
        }).collect();
        assert_eq!(carried, kept, "{stop:?}");
    }
}

#[test]
fn a_newer_frame_keeps_what_each_part_left_untaken_and_its_recycle_clears_it() {
    use p2_render::world::frame_facts::FilteredAntiportals;
    let id = ObjectId::from_index(1);
    let mut old = VmFrame::default();
    old.kept.travel = Some("Next".into());
    old.scene.material_switches.push(("Older".into(), None));
    old.scene.filtered_antiportals = FilteredAntiportals { main: vec![id], child: vec![id] };
    old.render.projector_actors = Some(FxHashSet::from_iter([id]));
    old.particles.emitter_changes.push(crate::emitter_changes::EmitterBatch { actor: id, slots: Some(crate::emitter_changes::EmitterSlots::default()), children: vec![] });
    old.lights.corona_shown.push((id, p2_math::Vector::ZERO, [0; 3].into()));
    let mut new = VmFrame::default().recycle(0.5);
    new.scene.material_switches.push(("Newer".into(), None));
    new.carry_from(&mut old);
    assert_eq!(new.kept.travel.as_deref(), Some("Next"));
    assert_eq!(new.scene.material_switches.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Older", "Newer"]);
    assert_eq!(new.render.projector_actors, Some(FxHashSet::from_iter([id])));
    assert_eq!(new.particles.emitter_changes.len(), 1);
    assert!(new.lights.corona_shown.is_empty() && new.scene.filtered_antiportals == FilteredAntiportals::default(), "a tick's own facts do not carry");
    new.scene.filtered_antiportals = FilteredAntiportals { main: vec![id], child: vec![id] };
    let new = new.recycle(0.25);
    assert_eq!(new.scene.filtered_antiportals, FilteredAntiportals::default());
    assert!(new.kept.travel.is_none() && new.scene.material_switches.is_empty() && new.render.projector_actors.is_none() && new.particles.emitter_changes.is_empty());
    assert_eq!(new.step, 0.25);
}

#[test]
fn ambient_gain_takes_the_sound_volume_setting_too() {
    assert!((ambient_gain(1.0, 1.0, 0.1) - 0.1).abs() < 1e-6);
    assert_eq!(ambient_gain(1.0, 2.0, 1.0), 1.0);
}

#[test]
fn only_the_cameras_draw_never_the_sun_alone() {
    let e = |n| Entity::from_raw_u32(n).unwrap();
    let (mut camera, overlay) = ([e(1), e(3), e(5)], [e(7)]);
    camera.sort_unstable();
    let seen: [&[Entity]; 2] = [&camera, &overlay];
    let shadow_only = EntityHashSet::from_iter([e(1), e(20)]);
    let mut drawn = DrawnEntities::default();
    drawn.fill(&seen);
    assert!(camera_drew(&drawn, &seen, &shadow_only, e(3), Some(e(10))));
    assert!(camera_drew(&drawn, &seen, &shadow_only, e(7), None));
    assert!(!camera_drew(&drawn, &seen, &shadow_only, e(4), Some(e(10))));
    assert!(!camera_drew(&drawn, &seen, &shadow_only, e(5), Some(e(20))));
    assert!(!camera_drew(&drawn, &seen, &shadow_only, e(1), None));
    drawn.fill(&[]);
    assert!(!camera_drew(&drawn, &[], &EntityHashSet::default(), e(1), None));
}

#[test]
fn the_drawn_entity_table_answers_as_the_sorted_lists_do() {
    use bevy::ecs::entity::EntityGeneration;
    let e = |n| Entity::from_raw_u32(n).unwrap();
    let later = |n| Entity::from_index_and_generation(e(n).index(), EntityGeneration::FIRST.after_versions(1));
    let mut camera = [e(1), e(3), later(5), e(9)];
    camera.sort_unstable();
    let movers = [e(2), later(9)];
    let mut drawn = DrawnEntities::default();
    let lists: [&[&[Entity]]; 3] = [&[&camera], &[&camera, &[e(40)]], &[&camera, &movers]];
    for seen in lists {
        drawn.fill(seen);
        for entity in (0..12).flat_map(|n| [e(n), later(n)]).chain([e(40)]) {
            assert_eq!(drawn.holds(seen, entity), seen.iter().any(|meshes| meshes.binary_search(&entity).is_ok()), "{entity:?}");
        }
    }
}

#[derive(Resource, Default)]
struct Seen(Vec<usize>);

#[derive(Resource)]
struct Particles(Handle<Mesh>);

fn mesh_changes_per_frame(mut app: App) -> Vec<usize> {
    app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default())).init_asset::<Mesh>().init_resource::<Seen>();
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
    app.insert_resource(Particles(mesh));
    let rewrite = |world: &mut World| {
        let handle = world.resource::<Particles>().0.clone();
        if let Some(mut mesh) = world.resource_mut::<Assets<Mesh>>().get_mut(&handle) {
            mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
        }
    };
    app.add_systems(PostUpdate, rewrite.in_set(PlaySystems::Present));
    app.add_systems(Last, |mut events: MessageReader<AssetEvent<Mesh>>, mut seen: ResMut<Seen>| {
        seen.0.push(events.read().filter(|event| matches!(event, AssetEvent::Modified { .. })).count());
    });
    app.finish();
    app.cleanup();
    for _ in 0..10 {
        app.world_mut().run_schedule(PostUpdate);
        app.world_mut().run_schedule(Last);
    }
    std::mem::take(&mut app.world_mut().resource_mut::<Seen>().0)
}

#[test]
fn presenting_the_canvas_and_lighting_it_before_extraction_share_a_valid_schedule() {
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default(), bevy::transform::TransformPlugin))
        .add_plugins((PlayPlugin, crate::animation::AnimationPlugin, crate::FrameOrderPlugin, crate::map::MapPresentPlugin))
        .add_plugins(p2_render::P2RenderPlugins);
    app.finish();
    app.cleanup();
    app.world_mut().schedule_scope(PostUpdate, |world, schedule| {
        schedule.initialize(world).expect("present, light and bind the result in one frame");
    });
}

#[test]
fn weapon_moved_in_the_pass_is_drawn_there_that_frame() {
    use bevy::transform::components::GlobalTransform;
    let mut app = App::new();
    app.add_plugins((TaskPoolPlugin::default(), bevy::transform::TransformPlugin, PlayPlugin)).init_resource::<ShadowOnly>();
    let weapon = app.world_mut().spawn(Transform::default()).id();
    app.add_systems(PostUpdate, (move |mut moved: Query<&mut Transform>| {
        if let Ok(mut transform) = moved.get_mut(weapon) {
            transform.translation.x += 1.0;
        }
    })
    .in_set(PlaySystems::Present));
    app.finish();
    app.cleanup();
    for frame in 1..=5 {
        app.world_mut().run_schedule(PostUpdate);
        let global = app.world().get::<GlobalTransform>(weapon).map(|g| g.translation().x);
        assert_eq!(global, Some(frame as f32));
    }
}

#[test]
fn particle_meshes_reach_the_renderer_in_the_frame_they_change() {
    let mut app = App::new();
    app.add_plugins(PlayPlugin).init_resource::<ShadowOnly>();
    assert_eq!(mesh_changes_per_frame(app), vec![1; 10]);
    let mut app = App::new();
    app.configure_sets(PostUpdate, PlaySystems::Present.after(AssetEventSystems));
    assert_eq!(mesh_changes_per_frame(app)[0], 0);
}

#[test]
fn steps_are_even_over_alternating_frame_times() {
    let mut clock = StepClock::default();
    let (short, long) = (3.0 / 240.0, 4.0 / 240.0);
    let steps: Vec<f32> = (0..60).map(|i| clock.step(if i % 2 == 0 { short } else { long })).collect();
    for &step in &steps[STEP_FRAMES..] {
        assert!((step - (short + long) / 2.0).abs() < 1e-6, "{step}");
    }
    let mut clock = StepClock::default();
    let (mut real, mut game) = (0.0f32, 0.0f32);
    for i in 0..1000 {
        let delta = 0.010 + 0.004 * ((i * 7919) % 13) as f32 / 12.0;
        real += delta;
        game += clock.step(delta);
        assert!((real - game).abs() < STEP_FRAMES as f32 * 0.014, "frame {i}: real {real}, game {game}");
    }
    assert_eq!(StepClock::default().step(1.0), MAX_STEP);
}

#[test]
fn the_look_runs_ahead_only_while_every_tick_turns_alike() {
    let mut look = LookAhead::default();
    let mut rotation = p2_math::Rotator { pitch: 0, yaw: 65000, roll: 0 };
    let view = |rotation, interpolating| p2_unreal::PlayerView { actor: None, location: p2_math::Vector::ZERO, rotation, behind: false, interpolating, cutscene: interpolating, bob_time: 0.0 };
    for interpolating in [true, false] {
        look.learn(&view(rotation, interpolating), None, Some(look.in_flight));
        for _ in 0..LOOK_SAMPLES {
            look.in_flight = [10.0, -4.0];
            rotation = p2_math::Rotator { pitch: rotation.pitch - 80, yaw: rotation.yaw + 200, roll: 0 };
            look.learn(&view(rotation, interpolating), None, Some(look.in_flight));
        }
        if interpolating {
            assert_eq!(look.ahead(rotation, rotation, [5.0, 2.0]), rotation, "a cutscene's own turn is not the mouse's");
            rotation = p2_math::Rotator { pitch: 0, yaw: 65000, roll: 0 };
        }
    }
    look.in_flight = [5.0, 0.0];
    let ahead = look.ahead(rotation, rotation, [5.0, 2.0]);
    assert_eq!((shortest_turn(rotation.yaw, ahead.yaw), shortest_turn(rotation.pitch, ahead.pitch)), (200, 40));
    let high = p2_math::Rotator { pitch: 17990, ..rotation };
    assert_eq!(look.ahead(high, high, [0.0, 50.0]).pitch, LOOK_PITCH_LIMITS[1]);

    for _ in 0..2 {
        look.in_flight = [10.0, 0.0];
        rotation.yaw += 900;
        look.learn(&view(rotation, false), None, Some(look.in_flight));
    }
    assert_eq!(look.ahead(rotation, rotation, [5.0, 0.0]).yaw, rotation.yaw);
}

#[test]
fn one_odd_sample_keeps_the_look_ahead_two_stop_it() {
    let samples = |odd: usize| (0..LOOK_SAMPLES).map(|i| if i < odd { 30.0 } else { 10.0 }).collect::<std::collections::VecDeque<f32>>();
    assert_eq!(LookAhead::scale(&samples(1)), 10.0);
    assert_eq!(LookAhead::scale(&samples(2)), 0.0);
}

const LOOK_TICK: f32 = 1.0 / 60.0;
const LOOK_TARGET: p2_math::Vector = p2_math::Vector::new(100.0, -40.0, 72.0);
const COUNTS_SENT: [f32; 2] = [10.0, 0.0];
const COUNTS_WAITING: [f32; 2] = [5.0, 0.0];
const TURN_PER_TICK: i32 = 200;
const LOOK_LEAD: i32 = 300;

fn first_person_at(yaw: i32) -> p2_unreal::PlayerView {
    p2_unreal::PlayerView { actor: Some(ObjectId::from_index(1)), location: LOOK_TARGET, rotation: p2_math::Rotator::new(0, yaw, 0), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 }
}

fn behind_at(yaw: i32) -> p2_unreal::PlayerView {
    let rotation = p2_math::Rotator::new(-5536, yaw, 0);
    p2_unreal::PlayerView { location: LOOK_TARGET - rotation.vector() * 166.0, rotation, behind: true, ..first_person_at(yaw) }
}

fn cutscene_at(yaw: i32) -> p2_unreal::PlayerView {
    p2_unreal::PlayerView { behind: false, interpolating: true, cutscene: true, ..behind_at(yaw) }
}

fn camera_at(view: p2_unreal::PlayerView) -> Transform {
    let placed = SceneView::look_from(view.location, view.rotation, Vec3::ZERO);
    Transform::from_translation(placed.position).with_rotation(placed.rotation)
}

fn look_world() -> World {
    let mut play = Play::default();
    play.set(Some(PlayWorld::with_actors([])));
    let mut world = World::new();
    world.insert_resource(play);
    world.insert_resource(PlayerInput { playing: true, ..PlayerInput::default() });
    world.init_resource::<OverlayLook>();
    world.spawn(SceneView::default());
    world
}

fn draw_look(world: &mut World, report: Option<p2_unreal::PlayerView>) -> Transform {
    use bevy::ecs::system::RunSystemOnce;
    let mut play = world.resource_mut::<Play>();
    let play = &mut *play;
    let shown = play.world.as_mut().expect("a world plays");
    shown.pass_time(LOOK_TICK / 2.0);
    if let Some(view) = report {
        shown.ready = Some(VmFrame { view: Some(view), step: LOOK_TICK, ..VmFrame::default() });
        assert!(shown.present(0), "the report is presented");
        play.look.track_in_flight(COUNTS_SENT, Some(&shown.frame), false);
    }
    play.backlog.mouse = COUNTS_WAITING;
    world.run_system_once(look_ahead).expect("the camera is placed");
    if let Some(view) = report {
        assert_eq!(world.resource::<OverlayLook>().0, Some(camera_at(view)), "the overlay keeps the game's newest view");
    }
    let camera = *world.query::<&SceneView>().single(world).expect("one camera");
    Transform::from_translation(camera.position).with_rotation(camera.rotation)
}

fn off_centre(camera: Transform) -> f32 {
    let to_target = Vec3::from(to_bevy(LOOK_TARGET)) - camera.translation;
    to_target.cross(camera.rotation * Vec3::NEG_Z).length()
}

#[test]
fn a_view_placed_by_its_own_turn_keeps_its_target_centred_under_the_mouse() {
    let views: [fn(i32) -> p2_unreal::PlayerView; 2] = [behind_at, cutscene_at];
    for view_at in views {
        let mut world = look_world();
        for tick in 0..4 * LOOK_SAMPLES as i32 {
            for report in [Some(view_at(65000 + tick * TURN_PER_TICK)), None] {
                let off = off_centre(draw_look(&mut world, report));
                assert!(off < 0.25, "tick {tick}: the target is {off} units off centre");
            }
        }
    }
}

#[test]
fn a_learned_look_ahead_ends_at_the_cut_behind_and_is_learned_anew_in_first_person() {
    let mut world = look_world();
    let mut yaw = 65000;
    let turn_ahead = |world: &mut World, ticks: usize, yaw: &mut i32| {
        for _ in 0..ticks {
            *yaw += TURN_PER_TICK;
            draw_look(world, None);
            draw_look(world, Some(first_person_at(*yaw)));
        }
        let camera = draw_look(world, None);
        assert_eq!(camera, camera_at(first_person_at(*yaw + LOOK_LEAD)), "first person runs ahead by the counts not yet shown");
    };
    turn_ahead(&mut world, LOOK_SAMPLES + 1, &mut yaw);

    yaw += 32768;
    for report in [Some(behind_at(yaw)), None] {
        assert_eq!(draw_look(&mut world, report), camera_at(behind_at(yaw)), "the cut behind shows the game's own view");
    }
    for _ in 0..2 * LOOK_SAMPLES {
        yaw += TURN_PER_TICK;
        for report in [Some(behind_at(yaw)), None] {
            let off = off_centre(draw_look(&mut world, report));
            assert!(off < 0.25, "the target is {off} units off centre");
        }
    }

    for report in [Some(first_person_at(yaw)), None] {
        assert_eq!(draw_look(&mut world, report), camera_at(first_person_at(yaw)), "the cut back shows the game's own view");
    }
    turn_ahead(&mut world, LOOK_SAMPLES, &mut yaw);
}

#[path = "play/mouse_turn.rs"]
mod mouse_turn;

const FRAME_TIME: f32 = 0.0039;

fn shown_motion(frames: usize, ready: impl Fn(usize) -> f64, step: impl Fn(usize) -> f64) -> Vec<f64> {
    let mix = |a: f64, b: f64, t: f32| a + (b - a) * f64::from(t);
    let (mut clock, mut points, mut tick) = (TickClock::default(), [0.0f64; 3], 0);
    (0..frames)
        .map(|frame| {
            let mut glide = clock.frame(FRAME_TIME);
            if ready(tick) <= frame as f64 * f64::from(FRAME_TIME) {
                points = [glide.pick(points[0], points[1], points[2], mix), points[2], points[2] + step(tick)];
                clock.tick(step(tick) as f32);
                glide = clock.glide();
                tick += 1;
            }
            glide.pick(points[0], points[1], points[2], mix)
        })
        .collect()
}

fn frame_steps(shown: &[f64]) -> Vec<f64> {
    let steps: Vec<f64> = shown.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(steps.iter().all(|&step| step >= 0.0), "{steps:?}");
    steps
}

fn mean(steps: &[f64]) -> f64 {
    steps.iter().sum::<f64>() / steps.len() as f64
}

#[test]
fn frame_rounded_ticks_show_as_even_motion() {
    for rate in [120.0, 106.0] {
        let period = 1.0 / rate;
        let steps = frame_steps(&shown_motion(1000, |tick| tick as f64 * period, |_| period));
        let steady = &steps[128..];
        let mean = mean(steady);
        for (frame, step) in steady.iter().enumerate() {
            assert!((step - mean).abs() <= mean * 0.05, "{rate} ticks a second, frame {frame}: {step} against {mean}");
        }
    }
}

#[test]
fn a_late_tick_neither_stops_nor_rushes_the_motion() {
    let period = 1.0 / 120.0;
    let late = |tick: usize| if tick.is_multiple_of(37) { 0.002 } else { 0.0 };
    let steps = frame_steps(&shown_motion(1000, |tick| tick as f64 * period + late(tick), |_| period));
    let steady = &steps[128..];
    let mean = mean(steady);
    for (frame, &step) in steady.iter().enumerate() {
        assert!(step > 0.0 && step <= mean * 1.5, "frame {frame}: {step} against {mean}");
    }
}

#[test]
fn after_a_gap_the_clock_jumps_forward_and_moves_on() {
    let (period, gap, first) = (1.0 / 120.0, 0.3, 200);
    let ready = |tick: usize| tick as f64 * period + if tick >= first { gap } else { 0.0 };
    let steps = frame_steps(&shown_motion(1000, ready, |tick| period + if tick == first { gap } else { 0.0 }));
    let jumps: Vec<usize> = (0..steps.len()).filter(|&frame| steps[frame] > gap / 2.0).collect();
    assert_eq!(jumps.len(), 1, "{steps:?}");
    assert!(steps[jumps[0] + 5..].iter().all(|&step| step > 0.0), "{steps:?}");
}

#[test]
fn with_the_look_ahead_off_a_steady_turn_never_steps_back() {
    let look = LookAhead::default();
    let period = 1.0f32 / 120.0;
    let place = |yaw| (p2_math::Vector { x: 0.0, y: 0.0, z: 0.0 }, p2_math::Rotator { pitch: 0, yaw, roll: 0 });
    let (mut clock, mut points, mut tick) = (TickClock::default(), [place(65000); 3], 0);
    let mut shown = Vec::new();
    for frame in 0..600 {
        let mut glide = clock.frame(FRAME_TIME);
        if tick as f32 * period <= frame as f32 * FRAME_TIME {
            tick += 1;
            points = [glide.pick(points[0], points[1], points[2], glided), points[2], place(65000 + (tick as f32 * 3.0 * 38.4) as i32)];
            clock.tick(period);
            glide = clock.glide();
        }
        let between = glide.pick(points[0], points[1], points[2], glided).1;
        shown.push(look.ahead(points[2].1, between, [0.0; 2]).yaw);
    }
    let turns: Vec<i32> = shown.windows(2).map(|pair| shortest_turn(pair[0], pair[1])).collect();
    assert!(turns.iter().all(|&turn| turn >= 0), "{turns:?}");
    assert!(turns[128..].iter().all(|&turn| turn > 0), "{turns:?}");
}

const LOOP_FRAMES: f32 = 20.0;

fn channel_at(sequence: usize, time: f32) -> ChannelTime {
    ChannelTime { animation: 1, sequence, time, length: LOOP_FRAMES, looping: true }
}

fn shown_channel(frames: usize, at: impl Fn(usize) -> ChannelTime) -> Vec<(f32, usize)> {
    let period = 1.0f32 / 120.0;
    let (mut clock, mut from, mut tick) = (TickClock::default(), None::<ChannelFrom>, 0);
    (0..frames)
        .map(|frame| {
            let mut glide = clock.frame(FRAME_TIME);
            if tick as f32 * period <= frame as f32 * FRAME_TIME {
                if tick > 0 {
                    from = Some(ChannelFrom::new(from.as_ref(), at(tick - 1), glide));
                }
                clock.tick(period);
                glide = clock.glide();
                tick += 1;
            }
            (glided_time(from.as_ref(), at(tick - 1), glide), tick - 1)
        })
        .collect()
}

fn loop_moves(shown: &[(f32, usize)]) -> Vec<f64> {
    shown
        .windows(2)
        .map(|pair| pair[1].0 - pair[0].0)
        .map(|moved| f64::from(if moved < -LOOP_FRAMES * 0.5 { moved + LOOP_FRAMES } else { moved }))
        .collect()
}

fn wraps(shown: &[(f32, usize)]) -> usize {
    shown.windows(2).filter(|pair| pair[1].0 < pair[0].0).count()
}

fn shown_in_tick(shown: &[(f32, usize)], tick: usize) -> Vec<f32> {
    shown.iter().filter(|&&(_, at)| at == tick).map(|&(time, _)| time).collect()
}

#[test]
fn a_loop_moves_evenly_across_its_wrap() {
    let shown = shown_channel(1000, |tick| channel_at(0, (tick as f32 * 0.25) % LOOP_FRAMES));
    assert!(shown.iter().all(|&(time, _)| (0.0..LOOP_FRAMES).contains(&time)), "{shown:?}");
    assert!(wraps(&shown) >= 4, "{shown:?}");
    let moves = loop_moves(&shown);
    let steady = &moves[128..];
    let mean = mean(steady);
    for (frame, &moved) in steady.iter().enumerate() {
        assert!((moved - mean).abs() <= mean * 0.05, "frame {frame}: {moved} against {mean}");
    }
}

#[test]
fn a_wrap_moves_no_more_than_one_tick_in_a_frame() {
    let step = |tick: usize| if tick.is_multiple_of(2) { 0.2 } else { 0.3 };
    let shown = shown_channel(1000, |tick| channel_at(0, (0..tick).map(step).sum::<f32>() % LOOP_FRAMES));
    assert!(wraps(&shown) >= 4, "{shown:?}");
    let moves = loop_moves(&shown);
    assert!(moves.iter().all(|&moved| (-1e-4..=0.3 + 1e-4).contains(&moved)), "{moves:?}");
}

#[test]
fn a_channel_that_drops_back_without_a_wrap_shows_the_tick_at_once() {
    let time = |tick: usize| match tick {
        0..90 => (tick as f32 * 0.25).min(19.0),
        90..160 => (tick - 90) as f32 * 0.25,
        _ => (tick - 160) as f32 * 0.25,
    };
    let shown = shown_channel(600, |tick| channel_at(0, time(tick)));
    for restart in [90, 160] {
        let times = shown_in_tick(&shown, restart);
        assert!(!times.is_empty() && times.iter().all(|&time| time == 0.0), "tick {restart}: {times:?}");
    }
}

#[test]
fn an_animation_played_once_and_started_again_shows_its_start_at_once() {
    let shown = shown_channel(600, |tick| ChannelTime { looping: false, ..channel_at(0, (tick as f32 * 0.25) % LOOP_FRAMES) });
    let times = shown_in_tick(&shown, 80);
    assert!(!times.is_empty() && times.iter().all(|&time| time == 0.0), "{times:?}");
}

#[test]
fn a_new_sequence_shows_at_once() {
    let at = |tick: usize| if tick < 80 { channel_at(0, (tick as f32 * 0.25) % LOOP_FRAMES) } else { channel_at(1, (tick - 80) as f32 * 0.25) };
    let times = shown_in_tick(&shown_channel(400, at), 80);
    assert!(!times.is_empty() && times.iter().all(|&time| time == 0.0), "{times:?}");
}

#[test]
fn a_backward_play_shows_each_tick_at_once() {
    let time = |tick: usize| 19.0 - tick as f32 * 0.1;
    let shown = shown_channel(400, |tick| channel_at(0, time(tick)));
    assert!(shown.iter().all(|&(at, tick)| at == time(tick)), "{shown:?}");
}

#[test]
fn a_glide_turns_the_short_way_round() {
    let rotator = |yaw| p2_math::Rotator { pitch: 0, yaw, roll: 0 };
    let (from, to) = (p2_math::Vector { x: 0.0, y: 0.0, z: 0.0 }, p2_math::Vector { x: 8.0, y: 0.0, z: -4.0 });
    let (location, rotation) = glided((from, rotator(65000)), (to, rotator(65536 + 464)), 0.25);
    assert_eq!((location, shortest_turn(65000, rotation.yaw)), (p2_math::Vector { x: 2.0, y: 0.0, z: -1.0 }, 250));
    assert_eq!(glided((from, rotator(65000)), (to, rotator(464)), 1.0).0, to);
}

#[test]
fn glided_bones_keep_their_length_while_they_turn() {
    use p2_assets::pose::Frame;
    let quarter = Frame { axes: [[0.0, 2.0, 0.0], [-2.0, 0.0, 0.0], [0.0, 0.0, 2.0]], origin: [4.0, 0.0, 0.0] };
    let from = vec![Frame { axes: [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]], origin: [0.0; 3] }];
    let mut half = vec![quarter; 3];
    glide_bones(&from, &[quarter], 0.5, &mut half);
    let axis = half[0].axes[0];
    assert!((axis[0] - 2f32.sqrt()).abs() < 1e-5 && (axis[1] - 2f32.sqrt()).abs() < 1e-5, "{axis:?}");
    assert_eq!((half.len(), half[0].origin), (1, [2.0, 0.0, 0.0]));
    glide_bones(&[], &[quarter], 0.5, &mut half);
    assert_eq!(half, vec![quarter]);
}

#[test]
fn the_vm_can_move_to_its_thread() {
    fn send<T: Send>() {}
    send::<Simulation>();
    send::<Job>();
    send::<VmFrame>();
}

#[test]
fn the_first_job_of_a_new_map_leaves_the_old_sound_sources_behind() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.init_resource::<FrameTimes>();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    world.init_resource::<PlayerInput>();
    let mut play = Play::default();
    play.set(Some(PlayWorld::with_actors([])));
    world.insert_resource(sound::SoundSources { generation: play.generation(), actors: vec![ObjectId::from_index(12)] });
    play.set(Some(PlayWorld::with_actors([])));
    world.insert_resource(play);
    world.run_system_once(hand_off).expect("hand off");
    let new = world.resource::<Play>().world().unwrap();
    assert!(new.fresh && new.frame.job_buffers.sounding.is_empty());
}

#[test]
fn fixed_jobs_keep_input_until_due_and_present_worker_results_between_steps() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.init_resource::<Time>();
    world.init_resource::<FrameTimes>();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    world.init_resource::<sound::SoundSources>();
    let mut play = Play { fixed: Some(SimulationClock::default()), ..Default::default() };
    play.set(Some(PlayWorld::with_actors([])));
    world.insert_resource(play);
    world.insert_resource(PlayerInput { mouse: [2.0, 3.0], key_events: vec![("Space", true)], ..Default::default() });
    let frame = |world: &mut World, ms| {
        world.resource_mut::<Time>().advance_by(Duration::from_millis(ms));
        world.run_system_once(gather_input).expect("gather input");
        world.run_system_once(hand_off).expect("hand off");
    };
    frame(&mut world, 5);
    assert_eq!(world.resource::<FrameTimes>().vm_frames, 0);
    assert_eq!(world.resource::<Play>().backlog.mouse, [2.0, 3.0]);
    assert_eq!(world.resource::<PlayerInput>().mouse, [0.0; 2]);
    frame(&mut world, 12);
    assert_eq!(world.resource::<FrameTimes>().vm_steps, 1);
    assert!(world.resource::<Play>().backlog.key_events.is_empty());
    assert_eq!(world.resource::<Play>().backlog.mouse, [0.0; 2]);
    frame(&mut world, 70);
    world.resource_mut::<Play>().wait_for_tick();
    frame(&mut world, 1);
    let times = world.resource::<FrameTimes>();
    assert_eq!((times.vm_frames, times.vm_steps), (2, 5));
    assert!(world.resource::<Play>().world().unwrap().fresh);
    assert_eq!(world.resource::<Play>().world().unwrap().step(), 4.0 / 60.0);
    frame(&mut world, 1);
    assert!(!world.resource::<Play>().world().unwrap().fresh);
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    frame(&mut world, 12);
    assert_eq!(world.resource::<FrameTimes>().vm_steps, 5);
}

#[test]
fn input_stays_where_it_was_read_while_no_map_is_played() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    world.init_resource::<Time>();
    world.init_resource::<Play>();
    world.insert_resource(PlayerInput { typed: "a".into(), mouse: [3.0, 4.0], ..Default::default() });
    world.run_system_once(gather_input).expect("the input system runs");
    assert_eq!(world.resource::<PlayerInput>().typed, "a");
    assert_eq!(world.resource::<Play>().backlog.mouse, [0.0; 2]);
    assert!(world.resource::<Play>().backlog.typed.is_empty());
}

#[test]
fn cull_distances_are_rebuilt_only_for_a_new_world_or_a_changed_actor() {
    use p2_render::world::frame_facts::FrameFacts;
    let actor = ObjectId::from_index(1);
    let mut shown = PlayWorld::with_actors([(actor, ActorSnapshot::kept_at([0.0; 3], None))]);
    shown.natives.put_word(actor, p2_unreal::classes::Actor::CullDistance, 500.0f32.to_bits());
    let mut play = Play::default();
    play.set(Some(shown));
    let mut world = World::new();
    world.insert_resource(play);
    world.init_resource::<FrameFacts>();
    let system = world.register_system(publish_frame_facts);
    let facts = |world: &World| (world.resource::<FrameFacts>().cull_version, world.resource::<FrameFacts>().cull_distances.get(&actor).copied());

    world.run_system(system).expect("the facts are published");
    let (built, reach) = facts(&world);
    assert_eq!(world.resource::<FrameFacts>().world_generation, world.resource::<Play>().generation());
    assert_eq!(reach, Some(500.0));
    world.run_system(system).expect("the facts are published");
    assert_eq!(facts(&world), (built, Some(500.0)));

    let mut play = world.resource_mut::<Play>();
    let shown = play.world_mut().expect("a world plays");
    shown.natives.put_word(actor, p2_unreal::classes::Actor::CullDistance, 800.0f32.to_bits());
    shown.changed.insert(actor);
    world.run_system(system).expect("the facts are published");
    assert_eq!(facts(&world), (built.wrapping_add(1), Some(800.0)));
    world.run_system(system).expect("same distance");
    assert_eq!(facts(&world), (built.wrapping_add(1), Some(800.0)));
    let mut play = world.resource_mut::<Play>();
    let shown = play.world_mut().unwrap();
    shown.actors.get_mut(&actor).unwrap().gone = true;
    world.run_system(system).expect("remove dead actor");
    assert_eq!(facts(&world), (built.wrapping_add(2), None));
    let first = world.resource::<FrameFacts>().world_generation;
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    world.run_system(system).expect("a new world replaces the old one directly");
    let next = world.resource::<FrameFacts>().world_generation;
    assert_ne!(first, next);
    assert_eq!(next, world.resource::<Play>().generation());
}

#[test]
fn filtered_antiportals_last_as_long_as_the_scene_they_belong_to() {
    use p2_render::world::frame_facts::{FilteredAntiportals, FrameFacts};
    let [first, second] = [1, 2].map(ObjectId::from_index);
    let playing = |filtered: &FilteredAntiportals| {
        let mut shown = PlayWorld::with_actors([]);
        shown.frame.scene.filtered_antiportals = filtered.clone();
        Some(shown)
    };
    let start = FilteredAntiportals { main: vec![first, second], child: vec![second] };
    let later = FilteredAntiportals { main: vec![first], child: vec![first, second] };
    let none = FilteredAntiportals::default();
    let mut world = World::new();
    world.init_resource::<Play>();
    world.init_resource::<FrameFacts>();
    let system = world.register_system(publish_frame_facts);
    let published = |world: &mut World| {
        world.run_system(system).unwrap();
        world.resource::<FrameFacts>().filtered_antiportals.clone()
    };
    world.resource_mut::<Play>().set(playing(&start));
    assert_eq!(published(&mut world), start);
    assert_eq!(published(&mut world), start, "a frame without a new tick keeps the list");
    world.resource_mut::<Play>().world_mut().unwrap().frame.scene.filtered_antiportals = later.clone();
    assert_eq!(published(&mut world), later);
    world.resource_mut::<Play>().take_vm();
    assert_eq!(published(&mut world), later, "travel keeps the old scene as it was");
    world.resource_mut::<Play>().set(playing(&none));
    assert_eq!(published(&mut world), none);
    world.resource_mut::<Play>().set(playing(&start));
    assert_eq!(published(&mut world), start);
    world.resource_mut::<Play>().set(None);
    assert_eq!(published(&mut world), none);
}

#[test]
fn travel_freezes_the_scene_but_unloading_clears_the_world_even_if_paused() {
    use p2_render::world::frame_facts::FrameFacts;
    let mut play = Play::default();
    play.set(Some(PlayWorld::with_actors([])));
    let mut world = World::new();
    world.insert_resource(play);
    world.init_resource::<FrameFacts>();
    let system = world.register_system(publish_frame_facts);
    world.run_system(system).unwrap();
    let mut paused = world.resource_mut::<FrameFacts>();
    paused.paused = true;
    paused.game_step = 0.0;
    paused.motion_blur = Some(p2_unreal::MotionBlur { blur_alpha: 128, alpha: 1.0 });
    world.resource_mut::<Play>().take_vm();
    world.run_system(system).unwrap();
    let retained = world.resource::<FrameFacts>();
    assert!(retained.in_play && retained.paused);
    assert_eq!(retained.motion_blur, None);
    let version = retained.cull_version;
    world.resource_mut::<Play>().set(None);
    world.run_system(system).unwrap();
    assert_eq!(*world.resource::<FrameFacts>(), FrameFacts { paused: true, cull_version: version.wrapping_add(1), ..Default::default() });
    world.run_system(system).unwrap();
    assert_eq!(world.resource::<FrameFacts>().cull_version, version.wrapping_add(1));
}

#[test]
fn a_dynamic_light_is_drawn_at_its_actors_shown_place() {
    let (carried, alone) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let mut world = PlayWorld::with_actors([(carried, ActorSnapshot::kept_at([30.0, 0.0, 0.0], None))]);
    let tick = p2_render_cpu::MeshLight { location: [10.0, 0.0, 0.0].into(), ..p2_render_cpu::MeshLight::default() };
    world.frame.lights.dynamic_lights = vec![(carried, tick), (alone, tick)];
    let shown: Vec<p2_math::Vector> = world.dynamic_lights().map(|light| light.location).collect();
    assert_eq!(shown, vec![world.place(carried).expect("a shown actor").0, tick.location]);
}

#[test]
fn a_ticks_step_reaches_the_frame_that_shows_it_and_no_later_frame() {
    let mut world = PlayWorld::with_actors([]);
    world.frame.step = 0.025;
    world.fresh = true;
    assert_eq!(world.step(), 0.025);
    world.fresh = false;
    assert_eq!((world.step(), world.game_step()), (0.0, 0.0));
}

#[test]
fn a_zone_adopts_the_same_sound_or_a_song_whose_name_holds_its_own() {
    let sound = ZoneSoundName::Sound(ObjectId::from_index(3));
    assert!(sound.adopts(&ZoneSoundName::Sound(ObjectId::from_index(3))));
    assert!(!sound.adopts(&ZoneSoundName::Sound(ObjectId::from_index(4))));
    assert!(ZoneSoundName::Song("dogpound.ogg".into()).adopts(&ZoneSoundName::Song("dogpound".into())));
    assert!(!sound.adopts(&ZoneSoundName::Song("dogpound".into())));
}

#[test]
fn the_paused_menu_keeps_its_report_time_but_loading_and_travel_still_hide_it() {
    let now = Instant::now();
    let mut world = PlayWorld::with_actors([]);
    world.frame.diagnostics.timing = Some(ReportTiming { first_input: Some(now), submitted: now, finished: now });
    world.frame.paused = true;
    world.frame.hud.pointer = Pointer::Drawn;
    assert!(world.report_timing().is_none());
    world.presented = true;
    for pointer in [Pointer::Drawn, Pointer::System, Pointer::Captured] {
        world.frame.hud.pointer = pointer;
        assert_eq!(world.report_timing().and_then(|report| report.first_input), Some(now));
    }
    world.frame.kept.travel = Some("elsewhere".into());
    assert!(world.report_timing().is_none());
    world.frame.paused = false;
    assert!(world.report_timing().is_none());
    world.frame.kept.travel = None;
    assert!(world.report_timing().is_some());
}
