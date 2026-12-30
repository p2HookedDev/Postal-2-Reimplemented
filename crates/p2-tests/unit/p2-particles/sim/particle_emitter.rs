use super::*;
use crate::props::{EmitterKind, ParticleSound};
use crate::{Emitter, EmitterSettings};
use p2_math::SRand;

fn emitter(mode: CollisionSound, index: Range, sounds: usize, chance: f32) -> ParticleEmitter {
    let one = Range::new(1.0, 1.0);
    let sound = ParticleSound { sound: None, radius: one, pitch: one, volume: one, probability: Range::new(chance, chance) };
    let props = EmitterProperties { max_particles: 1, collision_sound: mode, collision_sound_index: index, collision_sound_probability: one, sounds: vec![sound; sounds], ..EmitterProperties::default() };
    ParticleEmitter::new(props, &mut Rng::new(1))
}

fn hits() -> Hits {
    Hits { emitter: 0, spawns: Vec::new(), sounds: Vec::new(), sound_rng: SRand::new(1) }
}

fn played(emitter: &mut ParticleEmitter, count: usize) -> Vec<usize> {
    let (mut hits, mut rng) = (hits(), Rng::new(1));
    for _ in 0..count {
        emitter.play_hit_sound(0, Vector::ZERO, &mut hits, &mut rng);
    }
    hits.sounds.iter().map(|sound| sound.sound).collect()
}

#[test]
fn linear_global_steps_through_the_sounds() {
    assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 3, 1.0), 4), [0, 1, 2, 0]);
}

#[test]
fn linear_global_wraps_inside_the_index_range() {
    assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(1.0, 2.0), 4, 1.0), 3), [1, 2, 1]);
}

#[test]
fn linear_local_follows_the_hit_count() {
    let mut e = emitter(CollisionSound::LinearLocal, Range::new(0.0, 0.0), 3, 1.0);
    e.particles[0].hit_count = 2;
    assert_eq!(played(&mut e, 1), [2]);
}

#[test]
fn random_plays_the_first_sound_of_the_range() {
    assert_eq!(played(&mut emitter(CollisionSound::Random, Range::new(1.0, 1.0), 3, 1.0), 3), [1, 1, 1]);
}

#[test]
fn an_index_past_the_end_plays_the_last_sound() {
    assert_eq!(played(&mut emitter(CollisionSound::Random, Range::new(5.0, 5.0), 3, 1.0), 1), [2]);
}

#[test]
fn no_mode_or_no_sounds_plays_nothing() {
    assert!(played(&mut emitter(CollisionSound::None, Range::new(0.0, 0.0), 3, 1.0), 2).is_empty());
    assert!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 0, 1.0), 2).is_empty());
}

#[test]
fn the_probability_gate_uses_both_chances() {
    assert!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 0.0), 20).is_empty());
    assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 1.0), 20).len(), 20);
}

#[test]
fn a_played_sound_draws_pitch_radius_then_volume_after_both_chances() {
    let mut e = emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 1.0);
    let sound = &mut e.props.sounds[0];
    (sound.pitch, sound.radius, sound.volume) = (Range::new(0.0, 1.0), Range::new(0.0, 2.0), Range::new(0.0, 4.0));
    let (mut hits, mut rng) = (hits(), Rng::new(7));
    e.play_hit_sound(0, Vector::ZERO, &mut hits, &mut rng);
    let mut expected = Rng::new(7);
    let draws: Vec<f32> = (0..5).map(|_| expected.frand()).collect();
    let played = hits.sounds[0];
    assert_eq!((played.pitch, played.radius, played.volume), (1.0 - draws[2], 2.0 - 2.0 * draws[3], 4.0 - 4.0 * draws[4]));
}

#[test]
fn a_lifetime_centred_on_zero_fills_the_pool_and_leaves_a_clean_fraction() {
    let props = EmitterProperties { max_particles: 4, automatic_initial_spawning: true, lifetime_range: Range::new(-1.0, 1.0), ..EmitterProperties::default() };
    let mut e = ParticleEmitter::new(props, &mut Rng::new(1));
    let (owner, mut rng, others) = (Owner::default(), Rng::new(1), Others { before: &[], after: &[] });
    let rate = 4.0 / e.props.lifetime_range.center();
    assert_eq!(e.spawn_particles(0.0, rate, 0.0, &owner, &mut rng, &others), 0.0);
    assert_eq!(e.active_particles, 0);
    assert_eq!(e.spawn_particles(0.0, rate, 0.1, &owner, &mut rng, &others), 0.0);
    assert_eq!(e.active_particles, 4);
    assert_eq!(e.spawn_particles(0.25, 10.0, 0.25, &owner, &mut rng, &others), 0.75);
}

const FLOW_TICK: f32 = 0.125;

fn recycling_pool(kind: EmitterKind) -> EmitterProperties {
    EmitterProperties {
        kind,
        max_particles: 4,
        max_active_particles: Some(4),
        automatic_initial_spawning: true,
        respawn_dead_particles: true,
        lifetime_range: Range::new(0.5, 0.5),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    }
}

fn run_flow(sim: &mut Emitter, ticks: usize) {
    for _ in 0..ticks {
        sim.tick_owner(FLOW_TICK, Owner::default());
    }
}

#[test]
fn the_flow_rate_matches_the_births_of_empty_and_full_pools_behind_each_gate() {
    use EmitterKind::{Sprite, Strip, SuperSprite};
    let steady = |kind| EmitterProperties { particles_per_second: 16.0, ..recycling_pool(kind) };
    let cases = [
        ("sprite, batches replace the oldest", steady(Sprite), [16.0, 16.0]),
        ("super sprite without batches", EmitterProperties { allow_particle_spawn: false, ..steady(SuperSprite) }, [0.0, 8.0]),
        ("killed strip", EmitterProperties { kill_pending: true, ..steady(Strip) }, [0.0, 8.0]),
        ("strip without spawns", EmitterProperties { allow_particle_spawn: false, ..steady(Strip) }, [0.0; 2]),
        ("killed sprite", EmitterProperties { kill_pending: true, ..steady(Sprite) }, [0.0; 2]),
        ("killed super sprite", EmitterProperties { kill_pending: true, ..steady(SuperSprite) }, [0.0; 2]),
        ("sprite without a lifetime", EmitterProperties { lifetime_range: Range::new(0.0, 0.0), ..steady(Sprite) }, [0.0; 2]),
        ("sprite with a zero limit", EmitterProperties { max_particles: 0, ..steady(Sprite) }, [0.0; 2]),
        ("strip with a zero limit", EmitterProperties { max_particles: 0, ..steady(Strip) }, [0.0; 2]),
    ];
    for (case, props, [empty, full]) in cases {
        let mut sim = Emitter::new(EmitterSettings::default(), vec![props.clone()], 1);
        assert_eq!(sim.emitters()[0].flow_rate(), empty, "{case}: before the first tick");
        run_flow(&mut sim, 8);
        assert_eq!(sim.emitters()[0].flow_rate(), empty, "{case}: started empty");
        assert_eq!(sim.emitters()[0].last_serial() > 0, empty > 0.0, "{case}: started empty");

        let mut sim = Emitter::new(EmitterSettings::default(), vec![recycling_pool(props.kind)], 1);
        run_flow(&mut sim, 5);
        assert_eq!(sim.emitters()[0].last_serial(), 4, "{case}");
        sim.set_properties(0, props);
        assert_eq!(sim.emitters()[0].flow_rate(), full, "{case}: just filled");
        run_flow(&mut sim, 16);
        assert_eq!((sim.emitters()[0].last_serial() - 4) as f32, full * 16.0 * FLOW_TICK, "{case}: births");
        assert_eq!(sim.emitters()[0].flow_rate(), full, "{case}: after every lifetime ended");
    }
}

#[test]
fn the_flow_rate_holds_while_a_pool_fills_recycles_and_pauses_out_of_view() {
    for (seconds_before_inactive, born) in [(0.0, 11), (0.25, 3), (0.75, 6)] {
        let props = EmitterProperties { seconds_before_inactive, ..recycling_pool(EmitterKind::Strip) };
        let mut sim = Emitter::new(EmitterSettings::default(), vec![props], 1);
        for tick in 0..12 {
            assert_eq!(sim.emitters()[0].flow_rate(), 8.0, "{seconds_before_inactive} {tick}");
            run_flow(&mut sim, 1);
        }
        assert_eq!(sim.emitters()[0].flow_rate(), 8.0, "{seconds_before_inactive}");
        assert_eq!(sim.emitters()[0].last_serial(), born, "{seconds_before_inactive}");
    }
}

#[test]
fn a_pool_that_cannot_fill_flows_by_its_recycled_particles_until_a_script_fills_it() {
    let props = EmitterProperties { automatic_initial_spawning: false, initial_particles_per_second: 0.0, particles_per_second: 16.0, ..recycling_pool(EmitterKind::Sprite) };
    let mut sim = Emitter::new(EmitterSettings::default(), vec![props], 1);
    let mut born = 0;
    for (spawns, rate) in [(0, 0.0), (1, 2.0), (3, 16.0)] {
        for _ in 0..spawns {
            sim.spawn_one(0, Vector::ZERO, FirstUpdate::Run);
        }
        born += spawns;
        assert_eq!(sim.emitters()[0].last_serial(), born, "{rate}");
        assert_eq!(sim.emitters()[0].flow_rate(), rate);
        run_flow(&mut sim, 17);
        born = sim.emitters()[0].last_serial();
        run_flow(&mut sim, 16);
        assert_eq!((sim.emitters()[0].last_serial() - born) as f32, rate * 16.0 * FLOW_TICK, "{rate}");
        assert_eq!(sim.emitters()[0].flow_rate(), rate);
        born = sim.emitters()[0].last_serial();
    }
}

#[test]
fn a_delayed_or_disabled_pool_flows_only_while_it_spawns() {
    let props = EmitterProperties { initial_delay_range: Range::new(0.25, 0.25), ..recycling_pool(EmitterKind::Strip) };
    let mut sim = Emitter::new(EmitterSettings::default(), vec![props], 1);
    for (ticks, rate, born) in [(0, 0.0, 0), (1, 0.0, 0), (1, 8.0, 1), (4, 8.0, 4)] {
        run_flow(&mut sim, ticks);
        assert_eq!((sim.emitters()[0].flow_rate(), sim.emitters()[0].last_serial()), (rate, born));
    }
    for (disabled, rate, born) in [(true, 0.0, 4), (false, 8.0, 8)] {
        sim.emitters_mut()[0].set_disabled(disabled);
        assert_eq!(sim.emitters()[0].flow_rate(), rate);
        run_flow(&mut sim, 4);
        assert_eq!((sim.emitters()[0].flow_rate(), sim.emitters()[0].last_serial()), (rate, born));
    }
}

#[test]
fn a_burst_is_no_flow_and_a_dead_pool_stays_dry_when_recycling_returns() {
    for (particles_per_second, alive) in [(0.0, 0.0), (1.0, 1.0)] {
        let props = EmitterProperties { particles_per_second, respawn_dead_particles: false, ..recycling_pool(EmitterKind::Sprite) };
        let mut sim = Emitter::new(EmitterSettings::default(), vec![props.clone()], 1);
        for _ in 0..8 {
            assert_eq!(sim.emitters()[0].flow_rate(), alive);
            run_flow(&mut sim, 1);
        }
        run_flow(&mut sim, 1);
        assert!(sim.emitters()[0].all_particles_dead());
        assert_eq!(sim.emitters()[0].flow_rate(), 0.0, "{particles_per_second}");
        sim.set_properties(0, EmitterProperties { respawn_dead_particles: true, ..props });
        run_flow(&mut sim, 16);
        assert_eq!(sim.emitters()[0].last_serial(), 4);
        assert_eq!(sim.emitters()[0].flow_rate(), 0.0, "{particles_per_second}: recycling again");
    }
}
