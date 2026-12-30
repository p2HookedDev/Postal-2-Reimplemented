use super::*;
use crate::effects::liquids::drops::Sheet;
use crate::gpu::shaders::shader_const;
use crate::lighting::actor_light::LightEnvironment;
use crate::world::view::ShownScene;
use bevy::ecs::system::RunSystemOnce;
use p2_host::settings::MODERN_GRAPHICS;
use p2_render_cpu::MeshLight;

const LOOK: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_look.wesl"));
const DROPS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_drops.wesl"));

#[test]
fn the_live_pour_width_reaches_both_tubes_and_sheets_and_survives_the_stop() {
    use crate::effects::liquids::stream_ribbon::stream_radius;
    let actor = DrawnActor::default();
    let mut air = AirLiquids::default();
    for kind in [FluidType::Urine, FluidType::Gas, FluidType::Puke] {
        for width_scale in [1.0, 4.0, 0.7] {
            let pour = Pour {
                from: Vector::new(0.0, 0.0, 40.0), velocity: [Vector::new(120.0, 0.0, 0.0); 2],
                acceleration: Vector::new(0.0, 0.0, -950.0), rate: 10.0, flowing: true, width_scale,
            };
            let liquid = Liquid { kind, role: LiquidRole::Stream, has_primary: true, burning: false, pour: Some(pour) };
            let pouring = Pouring { actor: &actor, liquid, pour, origin: Vec3::ZERO, seconds: 0.01, cap: 8 };
            let mut mesh = AirMesh::default();
            pour_feeder(&mut air, &pouring, &|_, _| None, &mut mesh, &mut Vec::new());
            let expected = stream_radius(kind) * width_scale;
            assert!(!mesh.looks.is_empty());
            assert!(mesh.looks.iter().all(|look| (look[0] - expected).abs() < 1e-5), "{kind:?} {width_scale}");
            if !paste(kind) {
                assert!((Vec3::from_array(mesh.ways[0]).length() - expected).abs() < 1e-5);
            }
            let mut tail = AirMesh::default();
            let source = air.sources.get_mut(&actor.parent.to_bits()).unwrap();
            drain_tail(source, air.clock + 0.01, kind, &mut tail);
            assert!(!tail.looks.is_empty());
            assert!(tail.looks.iter().all(|look| (look[0] - expected).abs() < 1e-5));
        }
    }
}

#[test]
fn impact_beads_follow_the_surface_and_leave_the_deposit_to_the_script() {
    let actor = DrawnActor::default();
    let pour = Pour { from: Vector::ZERO, velocity: [Vector::ZERO; 2], acceleration: Vector::ZERO, rate: 1.0, width_scale: 1.0, flowing: true };
    let liquid = Liquid { kind: FluidType::Urine, role: LiquidRole::Stream, has_primary: true, burning: false, pour: Some(pour) };
    let mut pouring = Pouring { actor: &actor, liquid, pour, origin: Vec3::ZERO, seconds: 0.1, cap: 8 };
    let (mut drops, mut owed) = (Drops::default(), 0.0);
    let incoming = Vec3::new(-360.0, -90.0, 0.0);
    assert_eq!(impact_spray(&mut drops, &mut owed, &pouring, Vec3::ZERO, Vec3::X, incoming), 4);
    assert!(drops.list.iter().all(|d| d.velocity.x > 0.0 && d.volume == 0.0 && d.at.x > 0.0));
    assert_eq!(impact_spray(&mut drops, &mut owed, &pouring, Vec3::ZERO, Vec3::X, incoming), 0);
    drops.list.clear();
    pouring.liquid.burning = true;
    assert_eq!(impact_spray(&mut drops, &mut owed, &pouring, Vec3::ZERO, Vec3::X, incoming), 0);
    pouring.liquid.burning = false;
    for hz in [30, 165] {
        pouring.cap = 256;
        pouring.seconds = 1.0 / hz as f32;
        owed = 0.0;
        drops.list.clear();
        for _ in 0..hz {
            impact_spray(&mut drops, &mut owed, &pouring, Vec3::ZERO, Vec3::X, incoming);
        }
        assert!((63..=64).contains(&drops.list.len()));
    }
}

#[test]
fn contact_alignment_respects_the_first_solid_and_a_release_only_drains() {
    let contact = FluidHit { feeder: ObjectId::from_index(1), kind: FluidType::Urine, at: Vector::new(1.0, 0.0, 0.0), normal: Vector::new(0.0, 0.0, 1.0), seconds: 0.1, quantity: 1.0 };
    let mut path = [Vec3::Y * 40.0, Vec3::ZERO];
    assert!(!align_contact(&mut path, &contact, Vec3::ZERO, &|_, _| Some((Vec3::Y * 5.0, Vec3::Y))));
    assert!(align_contact(&mut path, &contact, Vec3::ZERO, &|_, _| Some((Vec3::X, Vec3::Y))));
    let mut rings = stream_arc(&path);
    time_arc(&mut rings, 200.0, 0.0);
    let stream = StreamDraw { kind: contact.kind, width_scale: 1.0, burn_reach: None, light: Vec3::ONE, retch: 0.0, speed: 200.0, fall: 0.0 };
    let mut source = Source { tail: Some((stream, rings)), poured: 0.0, ..Default::default() };
    let mut mesh = AirMesh::default();
    drain_tail(&mut source, 0.1, contact.kind, &mut mesh);
    assert!(mesh.centers[0][1] <= 21.0 && mesh.centers.last().unwrap()[1] < 0.01);
    drain_tail(&mut source, 0.3, contact.kind, &mut mesh);
    assert!(source.tail.is_none());
}

#[test]
fn the_shader_knows_the_shapes() {
    for (shape, name) in [(Shape::Ribbon, "SHAPE_RIBBON"), (Shape::Fall, "SHAPE_FALL"), (Shape::Tube, "SHAPE_TUBE"), (Shape::Sheet, "SHAPE_SHEET"), (Shape::Bloom, "SHAPE_BLOOM"), (Shape::Segment, "SHAPE_SEGMENT")] {
        assert_eq!(shader_const(LOOK, name), f64::from(shape as u8), "{name}");
    }
    assert_eq!(Shape::Tube.look(0.5, FluidType::Blood, 0.25), [0.5, 3.0, 2.0, 0.25]);
}

#[test]
fn fine_blood_drops_are_matte() {
    let matte = shader_const(LOOK, "MATTE_BELOW") as f32;
    assert!(SPRITE_RADII[1] <= matte);
    assert!(matte < shader_const(LOOK, "SHINY_ABOVE") as f32);
}

#[test]
fn drops_erode_out_by_the_life_they_die_at() {
    let record = DROPS.split("struct DropRecord {").nth(1).and_then(|rest| rest.split('}').next()).unwrap_or_default();
    let fields: Vec<&str> = record.split(',').map(str::trim).collect();
    assert_eq!(fields[..2], ["center: vec3<f32>", "life: f32"], "the life rides in word 3");
    assert!(SPRITE_AGE / MOST_AGE <= shader_const(DROPS, "ERODE_FROM") as f32, "a script's sprite is never eroded");
}

#[test]
fn a_sheet_keeps_its_launch_axis_and_carries_its_speed_along_it() {
    let sheet = Sheet { aim: Vec3::X, length: 20.0, width: 8.0, seed: 0.25, shape: Shape::Sheet };
    let drop = Drop { sheet: Some(sheet), life: 0.5, ..Drop::thrown(Vec3::ONE, Vec3::new(0.0, -30.0, 40.0), 0.0, FluidType::Blood, 0.0, 1) };
    let floats = bead_of(&drop, Vec3::ONE).map(f32::from_bits);
    assert_eq!(floats[3..8], [0.5, 50.0, 0.0, 0.0, 0.25]);
    assert_eq!(floats[12..16], [20.0, f32::from(FluidType::Blood as u8), f32::from(Shape::Sheet as u8), 8.0]);
    let resting = bead_of(&Drop { velocity: Vec3::ZERO, ..drop }, Vec3::ONE).map(f32::from_bits);
    assert!(Vec3::from_slice(&resting[4..7]).normalize().distance(Vec3::X) < 1e-5, "a sheet at rest keeps its axis");
}

#[test]
fn a_sheet_grows_to_two_thirds_by_fifteen_percent_of_its_life_and_is_full_by_seventy() {
    let [share, full] = ["SHEET_GROW_SHARE", "SHEET_GROW_FULL"].map(|name| shader_const(DROPS, name) as f32);
    let grow = |t: f32| ((1.0 - (-t / share).exp()) / (1.0 - (-full / share).exp())).min(1.0);
    assert!((grow(0.15) - 0.675).abs() < 0.01 && (grow(0.5) - 0.96).abs() < 0.03 && grow(full) == 1.0, "{} {}", grow(0.15), grow(0.5));
    let ease = shader_const(DROPS, "SHEET_EASE") as f32;
    let dissolve = |t: f32| t * t * (1.0 + ease * (1.0 - t));
    assert!((dissolve(0.5) - (-0.53 * 0.125 + 1.53 * 0.25)).abs() < 1e-4 && dissolve(1.0) == 1.0, "thin parts go first and the cores last to the end");
}

#[test]
fn the_drops_draw_back_to_front_and_a_segment_sorts_by_its_middle() {
    let fall = |x: f32| drop_record(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Blood, 0.0), 0.0, 0.0, 1.0);
    let segment = drop_record(Vec3::new(1.0, 0.0, 0.0), Vec3::new(18.0, 0.0, 0.0), Vec3::ONE, Shape::Segment.look(1.0, FluidType::Blood, 1.0), 0.0, 0.0, 1.0);
    let mut records = [fall(5.0), segment, fall(20.0)];
    drops_back_to_front(&mut records, Vec3::ZERO);
    assert_eq!(records, [fall(20.0), segment, fall(5.0)]);
}

#[test]
fn drops_as_far_keep_their_order() {
    let fall = |x: f32, seed: f32| drop_record(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Blood, 0.0), seed, 0.0, 1.0);
    let mut records = [fall(3.0, 0.1), fall(-3.0, 0.2), fall(9.0, 0.3), fall(3.0, 0.4), fall(0.0, 0.5)];
    drops_back_to_front(&mut records, Vec3::ZERO);
    assert_eq!(records, [fall(9.0, 0.3), fall(3.0, 0.1), fall(-3.0, 0.2), fall(3.0, 0.4), fall(0.0, 0.5)]);
}

#[test]
fn a_hidden_splash_follows_its_zone_and_script_lights_and_is_white_with_the_light_off() {
    let ambient = Vec3::new(0.25, 0.5, 0.125);
    let fire = MeshLight { dynamic: true, brightness: 128.0, ..MeshLight::default() };
    let modern = || Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() });
    let mut app = App::new();
    let lighting = LightEnvironment::new(Default::default(), vec![ambient.to_array()], 1.0);
    app.insert_resource(ShownScene { lighting: Some(lighting.into()), ..ShownScene::default() });
    app.insert_resource(FrameFacts { in_play: true, ..FrameFacts::default() }).insert_resource(modern());
    app.init_resource::<FrameLights>().init_resource::<GlowLights>().init_resource::<AirLiquids>();
    let parent = app.world_mut().spawn_empty().id();
    let liquid = Liquid { kind: FluidType::Blood, role: LiquidRole::Splash, has_primary: true, burning: false, pour: None };
    let hidden = |place| DrawnActor { parent, place, liquid: Some(liquid), ..DrawnActor::default() };
    app.insert_resource(DrawnParticles { actors: vec![hidden(None)], ..DrawnParticles::default() });
    app.add_systems(PostUpdate, follow_air_lights);
    let shown = |app: &mut App| {
        app.update();
        app.world().resource::<AirLiquids>().sources[&parent.to_bits()].shown
    };
    assert_eq!(shown(&mut app), Vec3::ONE, "no place to sample yet");
    app.world_mut().resource_mut::<DrawnParticles>().actors = vec![hidden(Some(Vector::ZERO))];
    assert_eq!(shown(&mut app), ambient);
    for (lights, light) in [(vec![fire], ambient + Vec3::from(fire.color(1.0)) * 0.5), (vec![], ambient)] {
        let publish = move |frame: ResMut<FrameLights>| FrameLights::publish(frame, &lights);
        app.world_mut().run_system_once(publish).expect("lights published");
        assert_eq!(shown(&mut app), light);
    }
    app.insert_resource(Settings::read(|_| String::new()));
    assert_eq!(shown(&mut app), Vec3::ONE, "the light is off");
    app.insert_resource(modern());
    assert_eq!(shown(&mut app), ambient);
}

#[test]
fn the_stream_never_follows_a_secondary_strip() {
    use crate::effects::particle_frame::DrawnEmitter;
    use p2_particles::StripPoint;
    let pour = Pour {
        from: Vector::ZERO, velocity: [Vector::new(120.0, 0.0, 0.0); 2],
        acceleration: Vector::new(0.0, 0.0, -950.0), rate: 10.0, flowing: true, width_scale: 1.0,
    };
    let liquid = Liquid { kind: FluidType::Urine, role: LiquidRole::Stream, has_primary: true, burning: false, pour: Some(pour) };
    let draw = |emitters| {
        let actor = DrawnActor { emitters, ..Default::default() };
        let pouring = Pouring { actor: &actor, liquid, pour, origin: Vec3::ZERO, seconds: 0.01, cap: 8 };
        let mut mesh = AirMesh::default();
        pour_feeder(&mut AirLiquids::default(), &pouring, &|_, _| None, &mut mesh, &mut Vec::new());
        mesh.centers
    };
    let strip = || {
        let strip = [0.0, -100.0].map(|x| StripPoint { location: Vector::new(x, 0.0, 0.0), size: 2.0, color: [255; 4] });
        DrawnEmitter { strip: strip.to_vec(), ..Default::default() }
    };
    let aimed = draw(vec![DrawnEmitter::default()]);
    assert!(aimed.last().is_some_and(|p| p[0] > 0.0));
    let with_spray = draw(vec![DrawnEmitter::default(), strip()]);
    assert!(with_spray == aimed, "the secondary strip redirected the stream");
    assert!(draw(vec![strip(), DrawnEmitter::default()]).last().is_some_and(|p| p[0] < 0.0));
}

#[test]
fn script_drops_respect_empty_slot_zero_on_streams_and_splashes() {
    use crate::effects::particle_frame::DrawnEmitter;
    use p2_particles::SpriteParticle;
    let emitter = |x: f32| {
        let sprite = SpriteParticle {
            location: Vector::new(x, 0.0, 0.0), previous: Vector::ZERO, size: [2.0; 2],
            up: Vector::new(0.0, 0.0, 1.0), right: Vector::new(0.0, 1.0, 0.0),
            color: [255; 4], uv: [0.0, 0.0, 1.0, 1.0], blend: None, serial: 1,
        };
        DrawnEmitter { sprites: vec![sprite], ..Default::default() }
    };
    let xs = |role, has_primary, emitters| {
        let liquid = Liquid { kind: FluidType::Urine, role, has_primary, burning: false, pour: None };
        let actor = DrawnActor { liquid: Some(liquid), emitters, ..Default::default() };
        let mut beads = Vec::new();
        script_drops(&actor, Vec3::ZERO, 0.01, &FxHashMap::default(), &mut beads);
        beads.iter().map(|bead| f32::from_bits(bead[0])).collect::<Vec<_>>()
    };
    assert_eq!(xs(LiquidRole::Stream, true, vec![emitter(1.0), emitter(2.0)]), [2.0]);
    assert_eq!(xs(LiquidRole::Stream, false, vec![emitter(2.0)]), [2.0]);
    assert_eq!(xs(LiquidRole::Splash, true, vec![emitter(1.0), emitter(2.0)]), [1.0]);
    assert!(xs(LiquidRole::Splash, false, vec![emitter(2.0)]).is_empty());
    assert!(xs(LiquidRole::Splash, false, Vec::new()).is_empty());
}

#[test]
fn a_pour_with_no_strip_follows_its_aim_and_stops_at_the_level() {
    let floor = |from: Vec3, to: Vec3| (from.y > 0.0 && to.y <= 0.0).then(|| (from.lerp(to, from.y / (from.y - to.y)), Vec3::Y));
    let (points, normal) = aimed(Vec3::new(0.0, 10.0, 0.0), Vec3::new(100.0, 0.0, 0.0), Vec3::NEG_Y * 950.0, &floor);
    assert!(normal.is_some());
    assert!(points.len() > 2 && points.len() <= AIMED_POINTS + 1);
    let last = points[points.len() - 1];
    assert!(last.y.abs() < 1e-4 && last.x > 0.0, "{last}");
    let record = drop_record(Vec3::X, Vec3::Y, Vec3::ONE, Shape::Fall.look(1.0, FluidType::Urine, 0.0), 0.25, 0.5, 2.0);
    let floats = record.map(f32::from_bits);
    assert_eq!(floats[0..8], [1.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.25]);
    assert_eq!(floats[8..16], [1.0, 1.0, 1.0, 0.5, 1.0, f32::from(FluidType::Urine as u8), f32::from(Shape::Fall as u8), 0.0]);
    assert!(AirMesh::default().into_mesh().is_none());
}
