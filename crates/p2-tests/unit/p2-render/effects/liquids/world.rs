use super::*;
use crate::effects::particle_frame::{DrawnActor, DrawnEmitter, EmitterShape};
use p2_handoff::{FluidType, ObjectId};

#[test]
fn a_stream_landing_piles_liquid_on_a_floor_a_wall_and_a_ceiling() {
    let hit = |normal: Vector| FluidHit { feeder: ObjectId::from_index(1), kind: FluidType::Urine, at: Vector::new(1.0, 2.0, 3.0), normal, seconds: 0.5, quantity: 1.0 };
    let floor = impact(&hit(Vector::new(0.0, 0.0, 1.0)));
    assert_eq!((floor.at, floor.feed, floor.face()), (Vector::new(1.0, 2.0, 3.0), Feed::Add(IMPACT_VOLUME * 0.5), None));
    let wall = Vector::new(1.0, 0.0, 0.0);
    assert_eq!(impact(&hit(wall)).face(), Some(wall));
    let ceiling = Vector::new(0.0, 0.0, -1.0);
    assert_eq!(impact(&hit(ceiling)).face(), Some(ceiling));
}

#[test]
fn a_grazing_stream_distributes_the_same_volume_across_frame_rates() {
    let mut kicks = Kicks::default();
    for steps in [30, 60, 165] {
        let mut sum = 0.0;
        let hit = FluidHit { feeder: ObjectId::from_index(7), kind: FluidType::Urine, at: Vector::ZERO, normal: Vector::new(0.0, 0.0, 1.0), seconds: 1.0 / steps as f32, quantity: 800.0 };
        for i in 0..steps {
            let feed = stream_impact(&hit, Vector::new(300.0, 0.0, -100.0), &mut kicks, i as f32 * hit.seconds);
            let Feed::Jet(volume, way) = feed.feed else { panic!() };
            assert!(way.x > 0.9 && way.z == 0.0);
            sum += volume;
        }
        assert!((sum - IMPACT_VOLUME).abs() < 0.001);
        assert_eq!(stream_impact(&hit, Vector::ZERO, &mut kicks, 0.0), impact(&hit));
    }
}

#[test]
fn a_landing_reaches_the_film_at_its_middle() {
    let landing = |volume: f32| LiquidLanding { at: Vec3::ZERO, normal: Vec3::Y, kind: FluidType::Urine, volume, velocity: Vec3::ZERO };
    assert_eq!(landing_radius(&landing(0.01)), DROP_TEXELS * TEXEL);
    let radius = landing_radius(&landing(400.0));
    assert!((400.0 / (PI * radius * radius) - film_of(FluidType::Urine)).abs() < 1e-4);
}

#[test]
fn a_fast_sliding_landing_smears_three_blots_along_its_slide_and_keeps_its_volume() {
    let landing = |velocity: Vec3| LiquidLanding { at: Vec3::new(5.0, 6.0, 7.0), normal: Vec3::Y, kind: FluidType::Blood, volume: 400.0, velocity };
    let smeared = |velocity: Vec3| {
        let mut feeds = Vec::new();
        smear(&landing(velocity), Vector::new(1.0, 2.0, 3.0), |_| Some(3.0), &mut feeds);
        feeds
    };
    let streak = smeared(Vec3::new(0.0, -300.0, 1000.0));
    let ends = [0.0, 8.0, 16.0].map(|along| Vector::new(1.0, 2.0 + along, 3.0));
    assert!(streak.len() == 3 && streak.iter().zip(ends).all(|(feeding, end)| (feeding.at - end).size() < 1e-3 && feeding.face().is_none()), "{streak:?}");
    assert!(streak.windows(2).all(|pair| pair[0].radius > pair[1].radius), "{streak:?}");
    assert_eq!(streak.iter().map(|feeding| match feeding.feed { Feed::Add(volume) | Feed::Hold(volume) | Feed::Jet(volume, _) => volume }).sum::<f32>(), 400.0);
    let slow = Feeding { at: Vector::new(1.0, 2.0, 3.0), radius: landing_radius(&landing(Vec3::ZERO)), kind: FluidType::Blood, feed: Feed::Add(400.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
    assert_eq!(smeared(Vec3::new(100.0, -300.0, 0.0)), [slow]);
}

#[test]
fn a_streak_toward_a_drop_off_keeps_all_its_volume_on_the_upper_floor() {
    let smeared = |speed: f32, floor: &dyn Fn(Vector) -> Option<f32>| {
        let landing = LiquidLanding { at: Vec3::ZERO, normal: Vec3::Y, kind: FluidType::Blood, volume: 400.0, velocity: Vec3::new(0.0, 0.0, speed) };
        let mut feeds = Vec::new();
        smear(&landing, Vector::new(1.0, 2.0, 3.0), floor, &mut feeds);
        feeds.iter().map(|feeding| (feeding.at.y, feeding.feed)).collect::<Vec<_>>()
    };
    let nosing = |edge: f32| move |spot: Vector| Some(if spot.y < edge { spot.z } else { spot.z - 12.0 });
    assert_eq!(smeared(400.0, &nosing(6.0)), [(2.0, Feed::Add(400.0))]);
    assert_eq!(smeared(1024.0, &nosing(12.0)), [(2.0, Feed::Add(200.0)), (10.0, Feed::Add(200.0))]);
    assert_eq!(smeared(1024.0, &|_: Vector| None), [(2.0, Feed::Add(400.0))]);
}

#[test]
fn splats_feed_the_face_they_lie_on_and_a_flow_trail_only_floors() {
    let sprite = |x: f32, [right, up]: [Vector; 2]| SpriteParticle {
        location: Vector::new(x, 0.0, 0.0),
        previous: Vector::new(x, 0.0, 0.0),
        size: [10.0; 2],
        up,
        right,
        color: [255; 4],
        uv: [0.0, 0.0, 1.0, 1.0],
        blend: None,
        serial: 0,
    };
    let (flat, on_wall, upright) = (
        [Vector::new(10.0, 0.0, 0.0), Vector::new(0.0, 10.0, 0.0)],
        [Vector::new(0.0, 10.0, 0.0), Vector::new(0.0, 0.0, 10.0)],
        [Vector::new(10.0, 0.0, 0.0), Vector::new(0.0, 0.0, 10.0)],
    );
    let emitter = |facing: Option<Vec3>, x: f32, axes: [Vector; 2]| DrawnEmitter { sprites: vec![sprite(x, axes)], shape: EmitterShape { facing, ..EmitterShape::default() }, ..DrawnEmitter::default() };
    let actor = |role: LiquidRole| DrawnActor {
        drawn: true,
        liquid: Some(Liquid { kind: FluidType::Urine, role, has_primary: true, burning: false, pour: None }),
        emitters: vec![
            emitter(Some(Vec3::Z), 1.0, flat),
            emitter(Some(Vec3::NEG_X), 2.0, on_wall),
            emitter(Some(Vec3::NEG_Z), 3.0, flat),
            emitter(None, 4.0, flat),
            emitter(Some(Vec3::NEG_Z), 5.0, upright),
        ],
        ..DrawnActor::default()
    };
    let fed = |role: LiquidRole| {
        let mut feeds = Vec::new();
        deposits(&DrawnParticles { actors: vec![actor(role)], ..DrawnParticles::default() }, &mut feeds);
        feeds.iter().map(|feeding| (feeding.at.x, feeding.face())).collect::<Vec<_>>()
    };
    assert_eq!(fed(LiquidRole::Trail), [(1.0, None), (2.0, Some(Vector::new(-1.0, 0.0, 0.0))), (3.0, Some(Vector::new(0.0, 0.0, -1.0)))]);
    assert_eq!(fed(LiquidRole::Flow), [(1.0, None)]);
    assert_eq!(fed(LiquidRole::Puddle), [(1.0, None)]);
    assert!(fed(LiquidRole::Stream).is_empty());

    let mut puddle = actor(LiquidRole::Puddle);
    let mut last = sprite(6.0, flat);
    last.color[3] = 100;
    puddle.emitters[0].sprites.push(last);
    let mut feeds = Vec::new();
    deposits(&DrawnParticles { actors: vec![puddle], ..Default::default() }, &mut feeds);
    assert_eq!(feeds.len(), 1);
    assert_eq!(feeds[0].at.x, 6.0);
    assert_eq!(feeds[0].feed, Feed::Hold(film_of(FluidType::Urine)));
}
