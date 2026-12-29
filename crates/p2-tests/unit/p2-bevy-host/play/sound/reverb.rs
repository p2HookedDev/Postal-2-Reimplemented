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
