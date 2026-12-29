use super::*;
use crate::gpu::shaders::shader_const;
use p2_math::Vector;

#[test]
fn the_shaders_hold_the_same_light_and_push_numbers() {
    let sprites = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/particle.wesl"));
    assert_eq!(shader_const(sprites, "PUFF_SUN") as f32, PUFF_SUN);
    assert_eq!(shader_const(sprites, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
    let droplets = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gpu_particles.wesl"));
    assert_eq!(shader_const(droplets, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
    let debris = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/debris.wesl"));
    assert_eq!(shader_const(debris, "LIGHT_LIMIT") as f32, LIGHT_LIMIT);
    assert_eq!(shader_const(droplets, "PUSHES"), PUSHES as f64);
    assert_eq!(shader_const(droplets, "UNPUSHED"), f64::from(UNPUSHED));
    assert_eq!(shader_const(droplets, "STREAK") as f32, STREAK);
    assert_eq!(shader_const(droplets, "MIST") as f32, MIST);
}

#[test]
fn the_pool_grows_with_the_level_up_to_its_cap() {
    assert_eq!(pool_size(0), 0);
    assert_eq!(pool_size(5), 5 * POOL_PER_LEVEL);
    assert_eq!(pool_size(10), POOL_CAP);
    assert_eq!(pool_size(20), POOL_CAP);
}

#[test]
fn the_pool_is_quiet_only_once_its_longest_droplet_is_over() {
    let longest = LONGEST_DROPLET_LIFE;
    let mut lives = Lives::default();
    lives.step(0.1, 0);
    assert_eq!(lives.live(64), 0, "an empty pool is quiet");
    lives.step(0.1, 3);
    assert_eq!(lives.live(64), 3);
    for _ in 0..100 {
        lives.step(0.0, 0);
    }
    assert_eq!(lives.live(64), 3, "a pause does not run the clock out");
    lives.step(longest * 0.5, 2);
    lives.step(longest * 0.5, 0);
    assert_eq!(lives.live(64), 5, "a droplet is never cut short");
    assert_eq!(lives.live(4), 4, "never more than the pool");
    lives.step(1.5, 0);
    assert_eq!(lives.live(64), 2, "the first births are over, the later ones still live");
    lives.step(longest, 0);
    assert_eq!(lives.live(64), 0);
    lives.step(0.1, 1);
    assert_eq!(lives.live(64), 1, "a new droplet wakes the pool");
}

#[test]
fn ring_writes_wrap_and_keep_the_newest() {
    assert_eq!(ring_writes(2, 8, 3), (vec![RingWrite { slot: 2, from: 0, len: 3 }], 5));
    assert_eq!(ring_writes(6, 8, 4), (vec![RingWrite { slot: 6, from: 0, len: 2 }, RingWrite { slot: 0, from: 2, len: 2 }], 2));
    assert_eq!(ring_writes(3, 4, 10), (vec![RingWrite { slot: 3, from: 6, len: 1 }, RingWrite { slot: 0, from: 7, len: 3 }], 3));
    assert_eq!(ring_writes(5, 8, 0), (Vec::new(), 5));
    assert_eq!(ring_writes(5, 0, 3), (Vec::new(), 0));
}

#[test]
fn a_push_holds_its_place_reach_and_speed() {
    Frame::assert_uniform_compat();
    let push = push_of(&Blast { at: Vector::new(1.0, 2.0, 3.0), radius: 48.0, push: 450.0, way: Vector::ZERO }, Vec3::new(10.0, 0.0, 0.0));
    assert_eq!((push.place.w, push.speed.x), (48.0, 450.0));
    assert_eq!(push.place.truncate(), Vec3::from(to_bevy(Vector::new(1.0, 2.0, 3.0))) + Vec3::new(10.0, 0.0, 0.0));
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(Droplet as "Droplet" in FILE, { place, velocity, colour, rect, shape, rest, light });
    shader_layout!(Push as "Push" in FILE, { place, speed });
    shader_layout!(Frame as "Frame" in FILE, { seconds, count, pushes, first, push });
}
