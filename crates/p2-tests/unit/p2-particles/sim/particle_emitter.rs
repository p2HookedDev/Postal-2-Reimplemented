use super::*;
use crate::props::ParticleSound;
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
