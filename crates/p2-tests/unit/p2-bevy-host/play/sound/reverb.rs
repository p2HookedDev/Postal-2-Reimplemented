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
