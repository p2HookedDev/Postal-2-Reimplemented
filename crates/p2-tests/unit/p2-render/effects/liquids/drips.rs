use p2_math::Vector;

use super::*;
use crate::effects::liquids::LiquidLanding;
use crate::effects::particle_frame::{DrawnEmitter, Liquid};
use crate::gpu::shaders::shader_const;

const DROPS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_drops.wesl"));
const STEP: f32 = 1.0 / 60.0;

fn floor(from: Vec3, to: Vec3) -> Option<(Vec3, Vec3)> {
    (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y))
}

fn bleeding(role: LiquidRole, pour: Option<Pour>, emitters: Vec<DrawnEmitter>) -> DrawnParticles {
    let liquid = Liquid { kind: FluidType::Blood, role, burning: false, pour };
    DrawnParticles { actors: vec![DrawnActor { drawn: true, liquid: Some(liquid), emitters, ..DrawnActor::default() }], ..DrawnParticles::default() }
}

fn run(air: &mut AirLiquids, drawn: &DrawnParticles, frames: usize) -> Vec<LiquidLanding> {
    let mut landed = Vec::new();
    for _ in 0..frames {
        drip(air, drawn, Vec3::ZERO, STEP, usize::MAX, &floor);
        air.drops.step(STEP, floor, &[], &mut landed);
    }
    landed
}

fn count(air: &AirLiquids, shape: Option<Shape>) -> usize {
    air.drops.list.iter().filter(|drop| drop.sheet.map(|sheet| sheet.shape) == shape).count()
}

#[test]
fn a_leak_pours_an_unbroken_thread_that_feeds_the_pool_and_hops_where_it_lands() {
    let pour = Pour { from: Vector::new(0.0, 0.0, 40.0), velocity: [Vector::new(15.0, 0.0, 0.0); 2], acceleration: Vector::new(0.0, 0.0, -550.0), rate: 15.0, flowing: true };
    let mut air = AirLiquids::default();
    let landed = run(&mut air, &bleeding(LiquidRole::Drip, Some(pour), Vec::new()), 60);
    let falling: Vec<&Drop> = air.drops.list.iter().filter(|drop| drop.sheet.is_none()).collect();
    assert!((118..=120).contains(&(falling.len() + landed.len())), "{} {}", falling.len(), landed.len());
    let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
    assert!(falling.iter().all(|drop| within(drop.radius, THREAD_RADIUS) && within(drop.life, THREAD_LIFE) && drop.drag == THREAD_DRAG));
    let poured: f32 = landed.iter().map(|landing| landing.volume).sum();
    assert!((0.45..0.65).contains(&(poured / THREAD_POUR)), "{poured}");
    assert!(landed.iter().all(|landing| landing.at.y.abs() < 1e-3 && landing.at.x > 0.0));
    assert!(count(&air, Some(Shape::Bloom)) >= 1, "it hops where it lands");
    let before = count(&air, None);
    run(&mut air, &bleeding(LiquidRole::Drip, Some(Pour { flowing: false, ..pour }), Vec::new()), 1);
    assert!(count(&air, None) <= before, "a stopped leak pours nothing");
}

fn sprite(serial: u32, fallen: f32) -> SpriteParticle {
    SpriteParticle {
        location: Vector::new(0.0, 0.0, 100.0 - fallen),
        previous: Vector::new(0.0, 0.0, 100.0),
        size: [2.0; 2],
        up: Vector::new(0.0, 0.0, 2.0),
        right: Vector::new(2.0, 0.0, 0.0),
        color: [255; 4],
        uv: [0.0, 0.0, 1.0, 1.0],
        blend: None,
        serial,
    }
}

#[test]
fn a_hidden_trail_does_not_drop_the_same_particle_twice() {
    let emitter = DrawnEmitter { sprites: vec![sprite(7, 0.1)], ..Default::default() };
    let mut drawn = bleeding(LiquidRole::Trail, None, vec![emitter]);
    let mut air = AirLiquids::default();
    for visible in [true, false, true] {
        drawn.actors[0].drawn = visible;
        run(&mut air, &drawn, 1);
    }
    assert_eq!(count(&air, None), 1);
}

#[test]
fn ceiling_drips_follow_their_source_across_reorders_and_start_over_on_replacement() {
    let emitter = |source, serial| DrawnEmitter { source: Some(source), sprites: vec![sprite(serial, 0.1)], ..Default::default() };
    let mut air = AirLiquids::default();
    let mut show = |children| {
        run(&mut air, &bleeding(LiquidRole::Trail, None, children), 1);
        (count(&air, None), air.drips.ceilings.len())
    };
    assert_eq!(show(vec![emitter(0, 51), emitter(1, 2)]), (2, 2));
    assert_eq!(show(vec![emitter(1, 2), emitter(0, 51)]), (2, 2));
    assert_eq!(show(vec![emitter(1, 3), emitter(2, 1)]), (4, 2));
    assert_eq!(show(vec![]), (4, 0));
}

#[test]
fn a_ceiling_trail_lets_each_new_drip_fall_whole_into_the_pool_and_hop() {
    let emitter = DrawnEmitter { sprites: vec![sprite(0, 0.0), sprite(1, 0.1), sprite(2, 30.0)], ..DrawnEmitter::default() };
    let drawn = bleeding(LiquidRole::Trail, None, vec![emitter]);
    let mut air = AirLiquids::default();
    assert!(run(&mut air, &drawn, 1).is_empty());
    assert_eq!(count(&air, None), 1, "only the drip just let go falls");
    let drop = air.drops.list[0];
    let fall = (2.0 * 99.9 / CEILING_GRAVITY).sqrt();
    assert!((drop.life - fall / WHOLE_UNTIL).abs() < 1e-3 && drop.volume == CEILING_POUR && drop.gravity == CEILING_GRAVITY);
    assert!(WHOLE_UNTIL <= shader_const(DROPS, "ERODE_FROM") as f32, "it lands before it erodes");
    let landed = run(&mut air, &drawn, 40);
    assert_eq!(landed.len(), 1);
    assert!(landed[0].volume == CEILING_POUR && landed[0].at.y.abs() < 1e-3);
    assert_eq!((count(&air, None), count(&air, Some(Shape::Bloom))), (0, CEILING_HOPS));
}

#[test]
fn the_sway_is_smooth_gradient_noise_within_one() {
    let samples: Vec<f32> = (0..400).map(|step| gradient1(step as f32 / 50.0, 7)).collect();
    assert!(samples.iter().all(|value| value.abs() <= 1.0));
    assert!(samples.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 0.2));
    assert!(samples.iter().step_by(50).all(|value| value.abs() < 1e-6), "zero at each whole number");
    assert!(samples.iter().any(|value| value.abs() > 0.2));
}
