use super::*;

fn effect(room: i32) -> ReverbSetting {
    ReverbSetting { zoned: true, room, environment: 0, ..ReverbSetting::PLAIN }
}

#[test]
fn a_first_off_keeps_the_plain_start_and_an_off_after_an_effect_silences_it() {
    let mut heard = ListenerReverb::default();
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::PLAIN));
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), None);
    assert_eq!(heard.hear(effect(-500)), Some(effect(-500)));
    assert_eq!(heard.hear(effect(-500)), None);
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::off(1.0)));
    assert_eq!(ListenerReverb::default().hear(effect(-10_000)), Some(effect(-10_000)));
    assert!(ReverbSetting::off(1.0).is_off() && !ReverbSetting::PLAIN.is_off());
}

#[test]
fn leaving_a_zone_effect_that_names_the_plain_environment_turns_it_off() {
    let zoned = ReverbSetting { environment: PLAIN_ENVIRONMENT, ..effect(-500) };
    let mut heard = ListenerReverb::default();
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::PLAIN));
    assert_eq!(heard.hear(zoned), Some(zoned));
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::off(1.0)));
    assert_eq!(heard.hear(ReverbSetting::off(1.0)), None);
}

#[test]
fn the_listener_keeps_a_held_room_and_drops_it_when_disabled_or_restarted() {
    let bus = Bus::new();
    let mut heard = ListenerReverb::default();
    let mut play = Play::default();
    let mut world = PlayWorld::with_actors([]);
    world.fresh = true;
    world.frame.audio.zone_reverb = Some(effect(-500));
    play.world = Some(world);
    heard.update(&play, &bus);
    assert!(bus.active());
    let mut world = play.world.take().unwrap();
    play.retaining_scene = true;
    heard.update(&play, &bus);
    assert_eq!(heard.heard, Some(effect(-500)));
    play.retaining_scene = false;
    world.frame.audio.zone_reverb = None;
    world.fresh = false;
    play.world = Some(world);
    heard.update(&play, &bus);
    assert!(bus.active());
    play.world.as_mut().unwrap().fresh = true;
    heard.update(&play, &bus);
    assert!(!bus.active());
    assert_eq!(heard.heard, None);

    let world = play.world.as_mut().unwrap();
    world.frame.audio.zone_reverb = Some(ReverbSetting::off(1.0));
    heard.update(&play, &bus);
    assert_eq!(heard.heard, Some(ReverbSetting::PLAIN));
    play.world.as_mut().unwrap().frame.audio.zone_reverb = Some(effect(-500));
    heard.update(&play, &bus);
    let world = play.world.as_mut().unwrap();
    world.frame.audio.zone_reverb = Some(ReverbSetting::off(1.0));
    world.frame.audio.sound_stop = Some(p2_unreal::SoundStop::All);
    heard.update(&play, &bus);
    assert_eq!(heard.heard, Some(ReverbSetting::PLAIN));
    play.world = None;
    heard.update(&play, &bus);
    assert!(!bus.active());
}

const RING_FRAMES: usize = RATE as usize / 2;

fn output_energy(output: &mut ReverbReturn, frames: usize) -> f32 {
    output.by_ref().take(frames * 2).map(|sample| sample * sample).sum()
}

fn strike(output: &mut ReverbReturn) {
    let mut voice = SendCursor::default();
    output.bus.send(&mut voice, 1.0);
    output_energy(output, 1);
    output.bus.send(&mut voice, 0.0);
}

fn old_and_new_rings(bus: &'static Bus, frames_in_room: usize, frames_away: Option<usize>) -> [f32; 2] {
    let mut output = ReverbReturn { bus, reverb: None, on: false, right: None };
    bus.set(effect(0));
    strike(&mut output);
    output_energy(&mut output, frames_in_room);
    if let Some(frames_away) = frames_away {
        bus.set(ReverbSetting::off(1.0));
        output_energy(&mut output, frames_away);
        bus.set(effect(0));
    }
    let old = output_energy(&mut output, RING_FRAMES);
    strike(&mut output);
    [old, output_energy(&mut output, RING_FRAMES)]
}

fn assert_only_new_sound_rings([stayed, left]: &'static [Bus; 2], frames_in_room: usize, frames_away: usize) {
    let [unbroken, _] = old_and_new_rings(stayed, frames_in_room, None);
    assert!(unbroken > 1e-4, "the impulse rings in a room that stays on: {unbroken}");
    let [old, new] = old_and_new_rings(left, frames_in_room, Some(frames_away));
    assert!(old < unbroken * 1e-6, "{old} of {unbroken} came back after {frames_away} frames off");
    assert!(new > unbroken * 0.5, "a new impulse rings again: {new} of {unbroken}");
}

#[test]
fn a_tail_cut_by_an_off_room_does_not_return_ten_seconds_later() {
    static BUSES: [Bus; 2] = [const { Bus::new() }; 2];
    assert_only_new_sound_rings(&BUSES, LEAD as usize, RATE as usize * 10);
}

#[test]
fn a_tail_cut_by_an_off_room_does_not_return_after_a_single_frame() {
    static BUSES: [Bus; 2] = [const { Bus::new() }; 2];
    assert_only_new_sound_rings(&BUSES, LEAD as usize, 1);
}

#[test]
fn a_send_still_queued_when_the_room_goes_off_is_not_heard_in_the_next_room() {
    static BUSES: [Bus; 2] = [const { Bus::new() }; 2];
    assert_only_new_sound_rings(&BUSES, 0, 1);
}

#[test]
fn the_room_can_turn_off_and_back_on_between_two_samples() {
    static BUSES: [Bus; 2] = [const { Bus::new() }; 2];
    assert_only_new_sound_rings(&BUSES, LEAD as usize, 0);
}

#[test]
fn a_continuing_voice_does_not_repeat_its_last_sample_into_the_next_room() {
    static ROOM: Bus = Bus::new();
    let mut output = ReverbReturn { bus: &ROOM, reverb: None, on: false, right: None };
    let mut voice = SendCursor::default();
    ROOM.set(effect(0));
    ROOM.send(&mut voice, 1.0);
    output_energy(&mut output, 1);
    ROOM.set(ReverbSetting::off(1.0));
    output_energy(&mut output, 1);
    ROOM.set(effect(0));
    ROOM.send(&mut voice, 0.0);
    assert_eq!(output_energy(&mut output, RING_FRAMES), 0.0);
    strike(&mut output);
    assert!(output_energy(&mut output, RING_FRAMES) > 1e-4);
}

#[test]
fn a_send_lands_ahead_of_the_read_point_held_or_averaged_to_the_output_rate() {
    let bus = Bus::new();
    let (mut slow, mut fast) = (SendCursor::default(), SendCursor::default());
    for frame in 0..LEAD {
        if frame % 2 == 0 {
            bus.send(&mut slow, 1.0);
        }
        bus.send(&mut fast, 2.0);
        bus.send(&mut fast, 4.0);
        assert_eq!(bus.take(), 0.0);
    }
    let heard: Vec<f32> = (0..6).map(|_| bus.take()).collect();
    assert_eq!(heard, [4.0; 6]);
}

#[test]
fn a_reverb_rings_on_after_its_input_and_dies_away() {
    let mut reverb = Reverb::new();
    reverb.set(&ReverbSetting { room: 0, ..ReverbSetting::PLAIN });
    let energy = |reverb: &mut Reverb, frames: usize, input: f32| (0..frames).map(|_| reverb.frame(input)).map(|[l, r]| l * l + r * r).sum::<f32>();
    energy(&mut reverb, 1, 1.0);
    let ringing = energy(&mut reverb, RATE as usize / 2, 0.0);
    energy(&mut reverb, RATE as usize * 3, 0.0);
    let after = energy(&mut reverb, RATE as usize / 2, 0.0);
    assert!(ringing > 1e-4 && after < ringing * 1e-4, "{ringing} {after}");
}

#[test]
fn an_off_room_is_silent_and_the_high_decay_is_held_to_the_air_absorption() {
    let mut reverb = Reverb::new();
    reverb.set(&ReverbSetting::off(1.0));
    assert!(reverb.room < 1e-4);
    let limited = ReverbSetting { decay: 10.0, decay_hf: 2.0, air_absorption_hf: -5.0, ..ReverbSetting::PLAIN };
    let free = ReverbSetting { flags: ALL_FLAGS & !DECAY_HF_LIMIT, ..limited };
    let (mut held, mut open) = (Reverb::new(), Reverb::new());
    held.set(&limited);
    open.set(&free);
    assert!(held.decay[0][2] < open.decay[0][2]);
}

#[test]
fn pans_lean_to_their_side() {
    assert_eq!(balance([0.0; 3]), [1.0, 1.0]);
    assert_eq!(balance([1.0, 0.0, 0.0]), [0.0, 1.0]);
    assert_eq!(balance([-0.5, 0.0, 0.0]), [1.0, 0.5]);
}

const LEVEL: f32 = 0.8;
const RADIUS: f32 = 200.0;
const DEVICE_ROLLOFF: f32 = 0.9;
const WALL: f32 = 0.35;
const NEAR: f32 = 50.0;
const FAR: f32 = 400.0;
const NEUTRAL: [f32; 3] = [1.0, 0.0, 1.0];

fn airless(room_rolloff: f32) -> ReverbSetting {
    ReverbSetting { air_absorption_hf: 0.0, room_rolloff, ..effect(-500) }
}

fn mono_at(distance: f32) -> HeardSound {
    HeardSound {
        actor: None, position: Vec3::X * distance, volume: LEVEL, radius: RADIUS, speed: 1.0, channels: rodio::ChannelCount::MIN,
        centred: false, stream: StreamFade::No, pan: Pan::default(), place: SoundPlace::Fixed,
    }
}

fn settled(muffle: Option<f32>) -> (Muffling, f32) {
    let mut muffling = Muffling::new();
    let reference = muffling.heard_radius(muffle, RADIUS, 0.0);
    (muffling, reference)
}

fn behind_wall(wall: f32, room_level: f32) -> [f32; 3] {
    [wall.powf(1.25), room_level * wall.powf(0.75), wall.powf(0.75)]
}

#[track_caller]
fn assert_levels(heard: [f32; 3], expected: [f32; 3], case: &str) {
    assert!(heard.iter().zip(expected).all(|(heard, expected)| (heard - expected).abs() < 1e-3), "{case}: dry, send and high are {heard:?}, not {expected:?}");
}

struct Room {
    world: bevy::ecs::world::World,
    schedule: bevy::ecs::schedule::Schedule,
}

impl Room {
    fn new(setting: ReverbSetting) -> Self {
        let mut stage = PlayWorld::with_actors([]);
        stage.frame.audio.rolloff = DEVICE_ROLLOFF;
        let mut world = bevy::ecs::world::World::new();
        world.insert_resource(Play { world: Some(stage), ..Default::default() });
        world.insert_resource(ListenerReverb { heard: Some(setting) });
        world.init_resource::<Assets<PannedSound>>();
        world.spawn(SceneView::default());
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(send_levels);
        Self { world, schedule }
    }

    fn open(&mut self, pan: Pan, gain: f32) -> Entity {
        let sound = self.world.resource_mut::<Assets<PannedSound>>().add(PannedSound { bytes: Arc::from([]), pan });
        let (player, _queue) = rodio::Player::new();
        let mut sink = AudioSink::new(player);
        sink.set_volume(Volume::Linear(gain));
        self.world.spawn((AudioPlayer(sound), PlaybackSettings::LOOP.with_volume(Volume::SILENT), sink)).id()
    }

    fn place(&mut self, heard: HeardSound, (muffling, reference): (Muffling, f32)) -> Entity {
        let loss = if heard.centred { 1.0 } else { source_gain(heard.channels, heard.position.length(), reference, DEVICE_ROLLOFF) };
        let voice = self.open(heard.pan.clone(), LEVEL * loss);
        self.world.entity_mut(voice).insert((heard, muffling));
        voice
    }

    fn hear(&mut self, setting: Option<ReverbSetting>) {
        self.world.resource_mut::<ListenerReverb>().heard = setting;
    }

    fn gain(&self, voice: Entity) -> f32 {
        self.world.get::<AudioSink>(voice).expect("the voice has a sink").volume().to_linear()
    }

    fn levels(&mut self, voice: Entity) -> [f32; 3] {
        self.schedule.run(&mut self.world);
        let player = self.world.get::<AudioPlayer<PannedSound>>(voice).expect("the voice has a player");
        let levels = self.world.resource::<Assets<PannedSound>>().get(&player.0).expect("the voice has its sound").pan.levels();
        [levels.dry, levels.send, levels.high]
    }
}

#[test]
fn a_wall_quietens_the_source_and_its_room_send_apart_from_distance() {
    for (muffle, distance, room_rolloff, room_gain) in [
        (None, NEAR, 0.0, 1.0),
        (None, FAR, 0.0, 1.0),
        (None, FAR, 0.5, 200.0 / 300.0),
        (Some(1.0), NEAR, 0.0, 1.0),
        (Some(1.0), FAR, 0.0, 1.0),
        (Some(1.0), NEAR, 0.5, 1.0),
        (Some(1.0), FAR, 0.5, 70.0 / 235.0),
    ] {
        let mut room = Room::new(airless(room_rolloff));
        let voice = room.place(mono_at(distance), settled(muffle));
        let mixed = room.gain(voice);
        let wall = if muffle.is_some() { WALL } else { 1.0 };
        let case = format!("wall {muffle:?}, distance {distance}, room rolloff {room_rolloff}");
        assert_levels(room.levels(voice), behind_wall(wall, LEVEL * room_gain), &case);
        assert_eq!(room.gain(voice), mixed, "{case}: the sink keeps its own mix");
    }
}

#[test]
fn separate_zones_reduce_the_wall_radius_down_to_the_same_minimum_as_distance() {
    let mut room = Room::new(airless(0.0));
    for (zone, ratio) in [(0.5, WALL * 0.5), (0.0, 1.0 / RADIUS)] {
        let voice = room.place(mono_at(NEAR), settled(Some(zone)));
        assert_levels(room.levels(voice), behind_wall(ratio, LEVEL), "different zones");
    }
}

#[test]
fn the_wall_follows_the_gliding_radius_without_moving_it() {
    let mut room = Room::new(airless(0.0));
    let (mut muffling, _) = settled(None);
    let halfway = muffling.heard_radius(Some(1.0), RADIUS, 0.5);
    let voice = room.place(mono_at(FAR), (muffling, halfway));
    for run in ["first run", "second run"] {
        assert_levels(room.levels(voice), behind_wall(135.0 / RADIUS, LEVEL), run);
    }
    let later = room.world.get_mut::<Muffling>(voice).expect("the voice is muffled").heard_radius(Some(1.0), RADIUS, 0.25);
    assert!((later - 102.5).abs() < 1e-3, "the glide went on to {later}");
}

#[test]
fn a_silent_room_keeps_the_wall_and_only_turning_eax_off_removes_it() {
    let mut room = Room::new(airless(0.0));
    let voice = room.place(mono_at(FAR), settled(Some(1.0)));
    let walled = behind_wall(WALL, LEVEL);
    assert_levels(room.levels(voice), walled, "in a room");
    room.hear(Some(ReverbSetting::off(DEVICE_ROLLOFF)));
    assert_levels(room.levels(voice), behind_wall(WALL, 0.0), "in a silent room");
    room.hear(None);
    assert_eq!(room.levels(voice), NEUTRAL);
    room.hear(Some(airless(0.0)));
    assert_levels(room.levels(voice), walled, "in a room again");
}

#[test]
fn a_held_scene_keeps_the_levels_it_had() {
    let mut room = Room::new(effect(-500));
    let voice = room.place(mono_at(FAR), settled(Some(1.0)));
    let before = room.levels(voice);
    assert_ne!(before, NEUTRAL);
    let mut play = room.world.resource_mut::<Play>();
    (play.world, play.retaining_scene) = (None, true);
    assert_eq!(room.levels(voice), before);
}

#[test]
fn a_voice_has_its_levels_before_its_sink_opens() {
    let mut room = Room::new(airless(0.0));
    let voice = room.place(mono_at(FAR), settled(Some(1.0)));
    let start = PlaybackSettings::LOOP.with_volume(Volume::Linear(room.gain(voice)));
    room.world.entity_mut(voice).remove::<AudioSink>().insert(start);
    assert_levels(room.levels(voice), behind_wall(WALL, LEVEL), "without a sink");
}

#[test]
fn only_placed_voices_take_the_wall_and_only_mono_ones_the_air_and_distance() {
    let mut room = Room::new(ReverbSetting { room_rolloff: 0.5, ..effect(-500) });
    let hidden = || settled(Some(1.0));
    let mono = room.place(mono_at(FAR), hidden());
    let stereo = room.place(HeardSound { channels: rodio::ChannelCount::MIN.saturating_add(1), ..mono_at(FAR) }, hidden());
    let centred = room.place(HeardSound { centred: true, ..mono_at(FAR) }, hidden());
    let unplaced = room.open(Pan::default(), LEVEL);
    let background = room.open(Pan::default(), LEVEL);
    room.world.entity_mut(background).insert(Background::Music);

    let [dry, send, high] = behind_wall(WALL, LEVEL * 70.0 / 235.0);
    let air = 10f32.powf(-5.0 * FAR * 0.0127 / 2000.0);
    assert_levels(room.levels(mono), [dry, send, high * air], "mono");
    assert_levels(room.levels(stereo), behind_wall(WALL, LEVEL), "stereo");
    for (voice, case) in [(centred, "centred"), (unplaced, "unplaced")] {
        assert_levels(room.levels(voice), [1.0, LEVEL, 1.0], case);
    }
    assert_eq!(room.levels(background), NEUTRAL);
}
