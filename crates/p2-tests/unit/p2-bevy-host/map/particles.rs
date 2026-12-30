use super::*;
use super::repeats::place_repeats;
use super::sprites::drawn_location;

#[path = "particles/lifecycle.rs"]
mod lifecycle;

#[path = "particles/looks.rs"]
mod look_tests;

#[test]
fn scene_targets_queries_do_not_conflict() {
    fn uses_scene_targets(_: SceneTargets) {}
    let mut system = bevy::ecs::system::IntoSystem::into_system(uses_scene_targets);
    bevy::ecs::system::System::initialize(&mut system, &mut bevy::ecs::world::World::new());
}

#[test]
fn sprites_move_evenly_every_frame_between_ticks() {
    let frames = 3;
    let place = |ticks: usize| -> Vector { [10.0 * ticks as f32, 0.0, 0.0].into() };
    let mut drawn = Vec::new();
    for newest in 1..5 {
        for frame in 0..frames {
            let shown = frame as f32 / frames as f32 - 0.25;
            drawn.push(drawn_location(place(newest - 1), place(newest), shown).x);
        }
    }
    assert_eq!(drawn[0], -2.5);
    for pair in drawn.windows(2) {
        assert!((pair[1] - pair[0] - 10.0 / frames as f32).abs() < 1e-3, "{drawn:?}");
    }
}

#[test]
fn newborn_sprites_do_not_move_before_their_birth_place() {
    use p2_particles::{EmitterProperties, EmitterSettings};
    let props = EmitterProperties { max_particles: 1, initial_particles_per_second: 0.0, particles_per_second: 0.0, automatic_initial_spawning: false, ..EmitterProperties::default() };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
    emitter.tick(1.0 / 120.0, [30.0, -5.0, 2.0].into(), [0; 3].into());
    emitter.spawn_one(0, [0.0; 3].into(), p2_particles::FirstUpdate::Skip);
    let sprite = emitter.sprites(0, p2_particles::View::default()).next().expect("a sprite");
    assert_eq!(sprite.previous, sprite.location);
    let (birth, moved): (Vector, Vector) = ([30.0, -5.0, 2.0].into(), [34.0, -5.0, 2.0].into());
    for shown in [0.0, 0.25, 0.5, 1.0] {
        assert_eq!(drawn_location(sprite.previous, sprite.location, shown), sprite.location);
        let x = drawn_location(birth, moved, shown).x;
        assert!((30.0..=34.0).contains(&x), "{shown}: {x}");
    }
    assert_eq!(drawn_location(birth, moved, 0.0), birth);
}

#[test]
fn sprites_stand_at_the_time_the_world_is_shown_at() {
    let (previous, newest): (Vector, Vector) = ([0.0; 3].into(), [8.0, 0.0, -4.0].into());
    assert_eq!(drawn_location(previous, newest, 1.0), newest);
    assert_eq!(drawn_location(previous, newest, 0.0), previous);
    assert_eq!(drawn_location(previous, newest, -0.25), Vector::from([-2.0, 0.0, 1.0]));
}

#[test]
fn an_emitter_on_a_bone_is_never_drawn_or_stepped_where_the_game_keeps_its_actor() {
    let kept_at = [5.0, 0.0, 0.0];
    let flash = crate::play::ActorSnapshot::kept_at(kept_at, Some(ObjectId::from_index(2)));
    let tick = 1.0 / 120.0;
    let unplaced = emitter_turn(None, &flash, Vector::ZERO, tick, 1.0);
    assert!(unplaced.hidden);
    assert_eq!(unplaced.step, None);
    let muzzle = Vector::from([5.0, 0.0, 98.0]);
    let placed = emitter_turn(Some((muzzle, [0; 3].into())), &flash, Vector::ZERO, tick, 1.0);
    assert!(!placed.hidden);
    assert_eq!(placed.step, Some(tick));
    assert_eq!(placed.owner.location, muzzle);
    assert_ne!(placed.owner.location, Vector::from(kept_at));
    assert_eq!(placed.here, Vec3::from(to_bevy(muzzle)));
}

#[test]
fn the_particle_step_never_draws_or_steps_a_flash_on_a_weapon_where_the_game_keeps_it() {
    use bevy::app::{App, TaskPoolPlugin, Update};
    let (flash, weapon) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let (kept_at, tick) = ([5.0, 0.0, 0.0], 1.0 / 120.0);
    let mut app = App::new();
    app.add_plugins(TaskPoolPlugin::default());
    app.init_resource::<Hud>().init_resource::<LevelCollision>().init_resource::<FrameTimes>().init_resource::<Assets<Mesh>>();
    app.init_resource::<DrawnParticles>().init_resource::<p2_render::world::view::AnimatedMaterials>();
    let mut play = Play::default();
    play.set(Some(PlayWorld::with_actors([(flash, crate::play::ActorSnapshot::kept_at(kept_at, Some(weapon)))])));
    app.insert_resource(play);
    let parent = app.world_mut().spawn(Transform::default()).id();
    app.world_mut().spawn((Transform::default(), SceneView::default()));
    app.init_resource::<Particles>();
    app.world_mut().resource_mut::<Particles>().add_flash(flash, parent);
    app.add_systems(Update, present_particles);
    let frame = |app: &mut App| {
        app.world_mut().resource_mut::<Play>().world_mut().expect("a world").present_step(tick);
        app.update();
        let turn = &app.world().resource::<Particles>().actors[0].turn;
        (turn.hidden, turn.step, turn.owner.location)
    };
    let (hidden, stepped, _) = frame(&mut app);
    assert!(hidden);
    assert_eq!(stepped, None);
    let muzzle = Vector::from([5.0, 0.0, 98.0]);
    let on_bone = crate::play::BoneFrame { location: muzzle, axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into(), [0.0, 0.0, 1.0].into()] };
    app.world_mut().resource_mut::<Play>().world_mut().expect("a world").shown.places.put_on_bone(flash, weapon, on_bone, on_bone);
    for _ in 0..3 {
        let (hidden, stepped, at) = frame(&mut app);
        assert!(!hidden);
        assert_eq!(stepped, Some(tick));
        assert_eq!(at, muzzle);
        assert_ne!(at, Vector::from(kept_at));
    }
}

fn particle_actor(actor: ObjectId, parent: Entity, simulation: Emitter, draws: Vec<EmitterDraw>) -> ParticleActor {
    ParticleActor {
        actor,
        simulation,
        parent,
        next_source: draws.len(),
        draws,
        objects: Vec::new(),
        slots: EmitterSlots::default(),
        cached_live: None,
        bounds: None,
        zone_box: None,
        overlay: None,
        canvas_view: None,
        repeats: Vec::new(),
        name: String::new(),
        zone_seen: true,
        drawn: true,
        born: std::time::Instant::now(),
        peak: 0,
        frames: ParticleFrames::default(),
        turn: Turn::default(),
        puddle_seed: None,
        liquid: None,
        reference_width: None,
        fluid: None,
        burning: false,
        tag: p2_unreal::NameId::NONE,
        removal: Removal::Running,
    }
}

impl Particles {
    pub(in crate::map) fn add_flash(&mut self, flash: ObjectId, parent: Entity) {
        let props = p2_particles::EmitterProperties {
            max_particles: 1,
            coordinate_system: CoordinateSystem::Relative,
            automatic_initial_spawning: false,
            initial_particles_per_second: 1000.0,
            ..Default::default()
        };
        let simulation = Emitter::new(Default::default(), vec![props], 1);
        let draw = EmitterDraw::default();
        self.actors.push(particle_actor(flash, parent, simulation, vec![draw]));
    }

    pub(in crate::map) fn set_flash_space(&mut self, coordinate_system: CoordinateSystem) {
        let simulation = &mut self.actors[0].simulation;
        let props = simulation.emitters()[0].props().clone();
        simulation.set_properties(0, p2_particles::EmitterProperties { coordinate_system, ..props });
    }
}

fn sprite_emitter_app() -> bevy::app::App {
    use bevy::app::{App, TaskPoolPlugin, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use p2_particles::{EmitterProperties, EmitterSettings};
    let actor = ObjectId::from_index(1);
    let mut app = App::new();
    app.add_plugins(TaskPoolPlugin::default());
    app.init_resource::<Hud>().init_resource::<LevelCollision>().init_resource::<FrameTimes>().init_resource::<Assets<Mesh>>();
    app.init_resource::<DrawnParticles>().init_resource::<p2_render::world::view::AnimatedMaterials>();
    let mut play = Play::default();
    play.set(Some(PlayWorld::with_actors([(actor, crate::play::ActorSnapshot::kept_at([0.0; 3], None))])));
    app.insert_resource(play);
    let parent = app.world_mut().spawn(Transform::default()).id();
    app.world_mut().spawn((Transform::default(), SceneView::default()));
    let draw = EmitterDraw::default();
    let props = EmitterProperties {
        max_particles: 4,
        automatic_initial_spawning: false,
        initial_particles_per_second: 1000.0,
        particles_per_second: 1000.0,
        acceleration: [0.0, 0.0, -300.0].into(),
        ..EmitterProperties::default()
    };
    let look = EmitterLook { after_serial: 0, parent, order: 0, image: Handle::default(), props: props.clone(), name: String::new(), fogless: false };
    let simulation = Emitter::new(EmitterSettings::default(), vec![props], 1);
    app.insert_resource(Particles { actors: vec![particle_actor(actor, parent, simulation, vec![draw])], born: vec![look], ..Particles::default() });
    p2_render::effects::particle_draw::init_drawing_resources(&mut app);
    app.insert_resource(p2_render::world::frame_facts::FrameFacts { in_play: true, ..Default::default() });
    app.add_systems(Update, (present_particles, p2_render::effects::particle_draw::draw_particles).chain());
    app
}

fn step_frame(app: &mut bevy::app::App) {
    app.world_mut().resource_mut::<Play>().world_mut().expect("a world").present_step(1.0 / 120.0);
    app.update();
}

#[test]
fn a_missing_first_snapshot_does_not_repeat_the_last_particle_step() {
    let mut app = sprite_emitter_app();
    step_frame(&mut app);
    let sample = |app: &bevy::app::App| {
        let pool = app.world().resource::<Particles>();
        let actor = &pool.actors[0];
        actor.simulation.sprites(0, p2_particles::View::default()).map(|p| (p.serial, p.location, p.previous)).collect::<Vec<_>>()
    };
    let before = sample(&app);
    assert!(!before.is_empty());
    app.world_mut().resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    for _ in 0..3 {
        app.update();
        assert_eq!(sample(&app), before);
        assert_eq!(app.world().resource::<Particles>().particle_counts(), (1, before.len()));
    }
    let actor = ObjectId::from_index(1);
    let restored = PlayWorld::with_actors([(actor, crate::play::ActorSnapshot::kept_at([0.0; 3], None))]);
    app.world_mut().resource_mut::<Play>().set(Some(restored));
    step_frame(&mut app);
    assert_ne!(sample(&app), before);
}

#[test]
fn direct_beam_spawns_use_the_current_childs_target_even_after_a_reset() {
    use p2_particles::{BeamEnd, BeamEndPoint, BeamProperties, EmitterProperties, EmitterSettings};
    use p2_unreal::ParticleSpawn;
    let [actor, a, b] = [1, 2, 3].map(ObjectId::from_index);
    let point = BeamEndPoint { actor_tag: "Lamp".into(), offset: RangeVector::default(), weight: 1.0 };
    let beam = BeamProperties { end_by: BeamEnd::Actor, end_points: vec![point], ..Default::default() };
    let props = EmitterProperties { kind: EmitterKind::Beam, beam, automatic_initial_spawning: false, max_particles: 1, ..Default::default() };
    let simulation = Emitter::new(EmitterSettings::default(), vec![props.clone(), props.clone()], 1);
    let mut group = particle_actor(actor, Entity::PLACEHOLDER, simulation, vec![EmitterDraw::default(), EmitterDraw::default()]);
    group.objects = vec![b, a];
    let mut particles = Particles { actors: vec![group], ..Default::default() };
    particles.index_particle_emitters(0);
    let targets = [(a, Vector::new(30.0, 0.0, 5.0)), (b, Vector::new(0.0, 60.0, 10.0))]
        .map(|(child, at)| BeamTargets { actor, child, locations: vec![Some(at)] });
    let spawn = |emitter| ParticleCommand::Spawn { lifetime: None, emitter, offset: Vector::ZERO, kind: ParticleSpawn::Direct };
    particles.apply_commands(Endings::Decide, vec![spawn(a), ParticleCommand::Reset { emitter: b, slots: 1, properties: props }, spawn(b)], &targets);
    let simulation = &particles.actors[0].simulation;
    for (index, target) in targets.iter().rev().enumerate() {
        let beams = simulation.beams(index);
        assert_eq!(beams.len(), 1);
        assert_eq!(beams[0].points.last().unwrap().location, target.locations[0].unwrap());
    }
}

#[test]
fn trail_indices_follow_append_removal_and_object_reuse() {
    let make = |id| {
        let mut actor = particle_actor(ObjectId::from_index(id), Entity::PLACEHOLDER, Emitter::new(Default::default(), vec![], 1), vec![]);
        actor.objects.push(ObjectId::from_index(id + 10));
        actor.liquid = Some(LiquidRole::Trail);
        actor
    };
    let mut pool = Particles::default();
    pool.actors.push(make(1));
    pool.index_particle_emitters(0);
    pool.actors.push(make(2));
    pool.index_particle_emitters(1);
    pool.actors.remove(0);
    pool.index_particle_emitters(0);
    assert!(!pool.actor_slots.contains_key(&ObjectId::from_index(1)));
    assert!(pool.particle_emitter(ObjectId::from_index(11)).is_none());
    assert_eq!(pool.particle_emitter(ObjectId::from_index(12)).unwrap().0.actor, ObjectId::from_index(2));
    pool.actors.push(make(1));
    pool.index_particle_emitters(1);
    assert_eq!(pool.actor_slots[&ObjectId::from_index(1)], 1);
    assert_eq!(pool.particle_emitters[&ObjectId::from_index(11)], (1, 0));
}

#[test]
fn undrawn_trail_activity_separates_timeout_from_kill() {
    let mut app = sprite_emitter_app();
    let mut pool = app.world_mut().resource_mut::<Particles>();
    let actor = &mut pool.actors[0];
    actor.liquid = Some(LiquidRole::Trail);
    actor.drawn = false;
    assert_eq!(pool.trail_activity().empty, 1);
    let simulation = &mut pool.actors[0].simulation;
    let mut props = simulation.emitters()[0].props().clone();
    props.seconds_before_inactive = 0.0;
    simulation.set_properties(0, props.clone());
    simulation.spawn_one(0, Vector::ZERO, p2_particles::FirstUpdate::Skip);
    assert_eq!(pool.trail_activity().no_timeout, 1);
    props.seconds_before_inactive = 1.0;
    pool.actors[0].simulation.set_properties(0, props);
    assert_eq!(pool.trail_activity().counting_down, 1);
    pool.actors[0].simulation.kill();
    assert_eq!(pool.trail_activity().draining, 1);
    pool.actors[0].drawn = true;
    assert_eq!(pool.trail_activity().draining, 0);
}

#[test]
fn deleted_trail_releases_its_parent_reports_and_indices() {
    let mut app = sprite_emitter_app();
    let (id, parent) = {
        let mut particles = app.world_mut().resource_mut::<Particles>();
        let actor = &mut particles.actors[0];
        actor.liquid = Some(LiquidRole::Trail);
        actor.objects.push(ObjectId::from_index(20));
        let pair = (actor.actor, actor.parent);
        particles.index_particle_emitters(0);
        pair
    };
    step_frame(&mut app);
    let mut gone = crate::play::ActorSnapshot::kept_at([0.0; 3], None);
    gone.gone = true;
    let mut world = PlayWorld::with_actors([(id, gone)]);
    world.watch(id);
    app.world_mut().resource_mut::<Play>().set(Some(world));
    step_frame(&mut app);
    let pool = app.world().resource::<Particles>();
    assert_eq!(pool.trail_activity(), TrailActivity::default());
    assert!(pool.actors.is_empty() && pool.actor_slots.is_empty() && pool.particle_emitters.is_empty());
    assert!(app.world().get_entity(parent).is_err());
    let world = app.world().resource::<Play>().world().unwrap();
    assert!(world.emitter_reports.is_empty() && !world.watched().any(|actor| actor == id));
}

#[test]
fn replacing_a_pending_report_reuses_storage_and_drops_stale_emitters() {
    let mut app = sprite_emitter_app();
    let first = ObjectId::from_index(20);
    let next = ObjectId::from_index(21);
    app.world_mut().resource_mut::<Particles>().actors[0].objects.push(first);
    step_frame(&mut app);
    let storage = {
        let play = app.world().resource::<Play>();
        let reports = &play.world().unwrap().emitter_reports;
        assert_eq!(reports[0].emitters[0].emitter, first);
        reports[0].emitters.as_ptr()
    };
    app.world_mut().resource_mut::<Particles>().actors[0].objects[0] = next;
    step_frame(&mut app);
    {
        let play = app.world().resource::<Play>();
        let reports = &play.world().unwrap().emitter_reports;
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].emitters.as_ptr(), storage);
        assert_eq!(reports[0].emitters[0].emitter, next);
    }
    app.world_mut().resource_mut::<Particles>().actors.clear();
    step_frame(&mut app);
    assert!(app.world().resource::<Play>().world().unwrap().emitter_reports.is_empty());
}

#[test]
fn a_fixed_emitters_sprite_records_keep_their_words() {
    use std::hash::{Hash, Hasher};
    let mut app = sprite_emitter_app();
    let mut key = rustc_hash::FxHasher::default();
    for _ in 0..5 {
        step_frame(&mut app);
        let records = &app.world().resource::<p2_render::effects::particle_draw::ParticleDraws>().records;
        assert_eq!(records.len(), 5, "a header and four sprites");
        records.hash(&mut key);
    }
    assert_eq!(key.finish(), 9_078_378_109_377_746_994);
}

fn lit_sprite_emitter_app() -> bevy::app::App {
    use p2_render::lighting::actor_light::LightEnvironment;
    use p2_render_cpu::MeshLight;
    let mut app = sprite_emitter_app();
    app.insert_resource(p2_host::settings::Settings::read(|query| if query == p2_host::settings::MODERN_GRAPHICS { "True".to_owned() } else { String::new() }));
    let lighting = LightEnvironment {
        lights: FxHashMap::default(),
        zone_ambients: vec![[0.1, 0.2, 0.3]],
        level_brightness: 1.0,
        sun: None,
        suns: Vec::new(),
        zone_suns: Vec::new(),
        terrain: Vec::new(),
    };
    app.insert_resource(p2_render::world::view::ShownScene { lighting: Some(Arc::new(lighting)), ..Default::default() });
    let glow = MeshLight { location: [0.0, 0.0, 40.0].into(), radius: 3.0, brightness: 255.0, saturation: 255, dynamic: true, ..MeshLight::default() };
    let publish = move |frame: ResMut<p2_render::lighting::bsp_light::FrameLights>| p2_render::lighting::bsp_light::FrameLights::publish(frame, &[glow]);
    bevy::ecs::system::RunSystemOnce::run_system_once(app.world_mut(), publish).expect("lights published");
    app
}

#[test]
fn a_fixed_emitters_lit_sprite_records_keep_their_words() {
    use std::hash::{Hash, Hasher};
    let mut app = lit_sprite_emitter_app();
    let mut key = rustc_hash::FxHasher::default();
    for _ in 0..5 {
        step_frame(&mut app);
        let records = &app.world().resource::<p2_render::effects::particle_draw::ParticleDraws>().records;
        assert_eq!(records.len(), 5, "a header and four sprites");
        assert_ne!(records[0][0..3], [0; 3], "lit");
        assert_ne!(records[0][4..7], [0; 3], "a script light's share");
        records.hash(&mut key);
    }
    assert_eq!(key.finish(), 9_119_684_805_991_967_389);
}

#[test]
fn the_hand_over_is_refilled_in_place() {
    let mut app = sprite_emitter_app();
    let places = |app: &bevy::app::App| {
        let drawn = app.world().resource::<DrawnParticles>();
        let mut places = vec![(drawn.actors.as_ptr() as usize, drawn.actors.capacity())];
        for slot in &drawn.actors {
            places.push((slot.emitters.as_ptr() as usize, slot.emitters.capacity()));
            for emitter in &slot.emitters {
                assert_eq!(emitter.sprites.len(), 4);
                places.push((emitter.sprites.as_ptr() as usize, emitter.sprites.capacity()));
                places.push((emitter.strip.as_ptr() as usize, emitter.strip.capacity()));
                places.push((emitter.beams.as_ptr() as usize, emitter.beams.capacity()));
            }
        }
        places
    };
    step_frame(&mut app);
    let first = places(&app);
    assert_eq!(first.len(), 5, "one actor with one emitter");
    step_frame(&mut app);
    assert_eq!(places(&app), first);
}

#[test]
fn an_explosion_pushes_by_its_own_reach_and_a_hits_effect_by_its_class() {
    let at = Vector::new(10.0, 20.0, 30.0);
    assert_eq!(blast_of("Transient.GrenadeExplosion3", Some((600.0, 60000.0)), at), Some(Blast { at, radius: 600.0, push: 600.0, way: Vector::ZERO }));
    assert_eq!(blast_of("Transient.NukeExplosion0", Some((1500.0, 900000.0)), at).map(|blast| blast.push), Some(PUSH_MOST));
    let hit = |(radius, push): (f32, f32)| Some(Blast { at, radius, push, way: Vector::ZERO });
    for shot in ["Transient.SmokeHitPuffMachineGun12", "Transient.SparkHitMachineGun4", "Transient.DirtClodsMachineGun81", "Transient.BloodImpactHeadShot2", "Transient.EDPistolPuff7", "Transient.PickupHitPuff0"] {
        assert_eq!(blast_of(shot, None, at), hit(SHOT), "{shot}");
    }
    for swing in ["Transient.SmokeHitPuffMelee3", "Transient.SmokeHitPuffSledge0"] {
        assert_eq!(blast_of(swing, None, at), hit(SWING), "{swing}");
    }
    for quiet in ["Transient.BulletTracer453", "Transient.xMuzzleFlashEmitter9", "Gayfish.Emitter3", "Transient.BloodTrail65"] {
        assert_eq!(blast_of(quiet, None, at), None, "{quiet}");
    }
}

#[test]
#[ignore = "CPU throughput probe"]
fn dormant_trail_throughput() {
    trail_probe(0.1);
}

#[test]
#[ignore = "CPU throughput probe"]
fn active_trail_throughput() {
    trail_probe(0.0);
}

fn trail_probe(timeout: f32) {
    use p2_particles::{EmitterProperties, EmitterSettings, Range};
    let mut app = sprite_emitter_app();
    let mut actors = Vec::new();
    let mut snapshots = Vec::new();
    for i in 1..=1000 {
        let id = ObjectId::from_index(i);
        snapshots.push((id, crate::play::ActorSnapshot::kept_at([0.0; 3], None)));
        let parent = app.world_mut().spawn((Transform::default(), ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: None }, Visibility::Hidden)).id();
        let props = EmitterProperties { max_particles: 17, lifetime_range: Range::new(100.0, 100.0), seconds_before_inactive: timeout, ..Default::default() };
        let mut simulation = Emitter::new(EmitterSettings::default(), vec![props], i);
        for _ in 0..17 {
            simulation.spawn_one(0, Vector::ZERO, p2_particles::FirstUpdate::Skip);
        }
        let draw = EmitterDraw::default();
        let mut actor = particle_actor(id, parent, simulation, vec![draw]);
        actor.objects.push(id);
        actor.liquid = Some(LiquidRole::Trail);
        actors.push(actor);
    }
    app.world_mut().resource_mut::<Play>().set(Some(PlayWorld::with_actors(snapshots)));
    app.world_mut().resource_mut::<Particles>().actors = actors;
    for _ in 0..25 {
        step_frame(&mut app);
    }
    let mut samples = [0; 101];
    for sample in &mut samples {
        let start = std::time::Instant::now();
        step_frame(&mut app);
        *sample = start.elapsed().as_micros();
    }
    let held = app.world().resource::<Particles>();
    assert_eq!(held.particle_counts(), (1000, 17000));
    assert!(held.actors.iter().all(|actor| !actor.drawn && actor.simulation.emitters()[0].inactive_for() > 0.1));
    samples.sort_unstable();
    eprintln!("1000 trails timeout={timeout} median={} us p95={} us", samples[50], samples[95]);
}

#[test]
fn hidden_slots_clear_once_and_refill_on_reentry() {
    let mut app = sprite_emitter_app();
    step_frame(&mut app);
    let pool = app.world().resource::<Particles>();
    let actor = &pool.actors[0];
    let mut slot = DrawnActor::default();
    let fill = |slot: &mut DrawnActor, seen| fill_draw_buffers(actor, slot, seen, p2_particles::View::default());
    fill(&mut slot, true);
    let count = slot.emitters[0].sprites.len();
    assert!(count > 0);
    for _ in 0..2 {
        fill(&mut slot, false);
        assert!(slot.emitters[0].sprites.is_empty());
        assert!(slot.mesh_reach.is_none());
    }
    fill(&mut slot, true);
    assert_eq!(slot.emitters[0].sprites.len(), count);
}

const EVERY_KIND: [EmitterKind; 5] = [EmitterKind::Sprite, EmitterKind::Strip, EmitterKind::Mesh, EmitterKind::Beam, EmitterKind::Spark];

fn actor_of_every_kind(coordinate_system: CoordinateSystem, at: Vector, parent: Entity) -> ParticleActor {
    use p2_particles::{EmitterProperties, FirstUpdate};
    let props = EVERY_KIND.map(|kind| EmitterProperties { kind, coordinate_system, max_particles: 3, automatic_initial_spawning: false, ..EmitterProperties::default() });
    let mut simulation = Emitter::new(Default::default(), props.to_vec(), 1);
    simulation.tick(1.0 / 60.0, at, [0; 3].into());
    for index in 0..EVERY_KIND.len() {
        for step in 1..=3u8 {
            simulation.spawn_one(index, [10.0 * f32::from(step), 4.0, 2.0].into(), FirstUpdate::Skip);
        }
    }
    let draws = EVERY_KIND.map(|kind| EmitterDraw { mesh_reach: (kind == EmitterKind::Mesh).then_some(1.0), ..Default::default() });
    let mut actor = particle_actor(ObjectId::from_index(1), parent, simulation, draws.into());
    (actor.turn.owner, actor.turn.shown, actor.turn.seen) = (*actor.simulation.owner(), 1.0, true);
    actor
}

fn places(slot: &DrawnActor) -> Vec<Vec<Vector>> {
    slot.emitters.iter().map(|DrawnEmitter { sprites, strip, beams, sparks, meshes, .. }| {
        let sprites = sprites.iter().map(|sprite| sprite.location);
        let beams = beams.iter().flat_map(|beam| &beam.points).map(|point| point.location);
        let sparks = sparks.iter().flat_map(|spark| [spark.from, spark.to]);
        sprites.chain(strip.iter().map(|point| point.location)).chain(beams).chain(sparks).chain(meshes.iter().map(|mesh| mesh.location)).collect()
    }).collect()
}

#[test]
fn every_kind_follows_its_owner_on_a_frame_without_a_tick() {
    use hud::canvas_actors::CanvasEmitter;
    use p2_particles::View;
    let [first, moved, second] = [[100.0, 20.0, 0.0], [130.0, -40.0, 8.0], [0.0, 500.0, 30.0]].map(Vector::from);
    let quarter_turn = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].map(Vector::from);
    let half_turn = [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]].map(Vector::from);
    let bone = CanvasEmitter { slot: 1, place: crate::play::BoneFrame { location: second, axes: half_turn }.placement(), view: None, shown: None };
    let snapshot = crate::play::ActorSnapshot::kept_at([0.0; 3], None);
    let mut misplaced = Vec::new();
    for coordinate_system in [CoordinateSystem::Relative, CoordinateSystem::Independent] {
        let mut world = bevy::ecs::world::World::new();
        let parent = world.spawn_empty().id();
        let mut actor = actor_of_every_kind(coordinate_system, first, parent);
        let mut original = DrawnActor::default();
        fill_draw_buffers(&actor, &mut original, true, View::default());
        let ticked = places(&original);

        let turn = emitter_turn(Some((moved, [0, 16384, 0].into())), &snapshot, Vector::ZERO, 0.0, 1.0);
        assert_eq!(turn.step, None);
        actor.turn = Turn { seen: true, ..turn };
        assert_eq!(actor.simulation.owner().location, first);
        fill_draw_buffers(&actor, &mut original, true, View::default());
        let mut slots = Vec::new();
        place_repeats(&mut world.commands(), &mut actor, [bone].into_iter(), Vec3::ZERO);
        fill_repeats(std::slice::from_ref(&actor), &mut slots, |_| View::default());

        for (pose, shown, location, axes) in [("original", &original, moved, quarter_turn), ("repeat", &slots[0].shown, second, half_turn)] {
            for ((kind, before), after) in EVERY_KIND.iter().zip(&ticked).zip(&places(shown)) {
                assert!(!before.is_empty(), "{kind:?}");
                assert_eq!(before.len(), after.len(), "{pose} {kind:?}");
                let expected = |at: Vector| if coordinate_system == CoordinateSystem::Relative { p2_math::rotate_by(&axes, at - first) + location } else { at };
                if before.iter().zip(after).any(|(&before, &after)| (after - expected(before)).size() >= 0.01) {
                    misplaced.push((pose, *kind, coordinate_system));
                }
            }
        }
    }
    assert!(misplaced.is_empty(), "{misplaced:?}");
}

#[test]
fn the_culling_box_is_measured_again_only_for_a_move_the_step_does_not_see() {
    let [first, moved] = [[100.0, 20.0, 0.0], [130.0, -40.0, 8.0]].map(Vector::from);
    let snapshot = crate::play::ActorSnapshot::kept_at([0.0; 3], None);
    let turn = |at: Vector, step: f32| emitter_turn(Some((at, [0; 3].into())), &snapshot, Vector::ZERO, step, 1.0);
    let (paused, tick) = (0.0, 1.0 / 60.0);
    for coordinate_system in [CoordinateSystem::Relative, CoordinateSystem::Independent] {
        let mut actor = actor_of_every_kind(coordinate_system, first, Entity::PLACEHOLDER);
        let there = particles_box(&actor, actor.turn.owner).unwrap();
        let shift = if coordinate_system == CoordinateSystem::Relative { Vec3::from(to_bevy(moved - first)) } else { Vec3::ZERO };
        let same = |found: Option<(Vec3, Vec3)>, shift: Vec3| {
            let (min, max) = found.expect("a box");
            min.abs_diff_eq(there.0 + shift, 0.01) && max.abs_diff_eq(there.1 + shift, 0.01)
        };

        for step in [paused, tick] {
            move_bounds(&mut actor, &turn(first, step));
            assert!(actor.bounds.is_none(), "the emitter stands still");
        }
        move_bounds(&mut actor, &turn(moved, tick));
        assert!(actor.bounds.is_none(), "the step measures it");
        for back in [paused, tick] {
            let away = turn(moved, paused);
            move_bounds(&mut actor, &away);
            assert!(same(actor.bounds, shift), "{coordinate_system:?}");
            actor.turn = away;
            let returned = turn(first, back);
            move_bounds(&mut actor, &returned);
            assert!(same(actor.bounds, Vec3::ZERO), "{coordinate_system:?} back in a step of {back}");
            actor.turn = returned;
        }
        assert_eq!(actor.simulation.owner().location, first);
    }
}

#[test]
fn a_repeat_moves_relative_particles_of_every_kind_and_leaves_world_ones() {
    use hud::canvas_actors::CanvasEmitter;
    use p2_particles::View;
    let first = Vector::from([100.0, 20.0, 0.0]);
    let second = Vector::from([0.0, 500.0, 30.0]);
    let quarter_turn = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].map(Vector::from);
    let bone = CanvasEmitter { slot: 1, place: crate::play::BoneFrame { location: second, axes: quarter_turn }.placement(), view: None, shown: None };
    for coordinate_system in [CoordinateSystem::Relative, CoordinateSystem::Independent] {
        let mut world = bevy::ecs::world::World::new();
        let parent = world.spawn_empty().id();
        let mut actor = actor_of_every_kind(coordinate_system, first, parent);
        (actor.liquid, actor.fluid) = (Some(LiquidRole::Trail), Some(FluidType::Blood));
        let mut original = DrawnActor::default();
        fill_draw_buffers(&actor, &mut original, true, View::default());
        assert!(original.liquid.is_some());
        let original = places(&original);

        let mut slots = Vec::new();
        place_repeats(&mut world.commands(), &mut actor, [bone].into_iter(), Vec3::ZERO);
        fill_repeats(std::slice::from_ref(&actor), &mut slots, |_| View::default());
        world.flush();
        let [repeat] = &slots[..] else { panic!("one repeat") };
        assert_eq!((repeat.source, repeat.shown.overlay, repeat.shown.seen), (parent, Some(1), true));
        assert!(repeat.shown.liquid.is_none(), "liquid effects see the emitter once");
        let copy = repeat.shown.parent;
        let repeated = places(&repeat.shown);
        for ((kind, before), after) in EVERY_KIND.iter().zip(&original).zip(&repeated) {
            assert!(!before.is_empty(), "{kind:?}");
            assert_eq!(before.len(), after.len(), "{kind:?}");
            for (&before, &after) in before.iter().zip(after) {
                let from = before - first;
                let expected = if coordinate_system == CoordinateSystem::Relative { second + Vector::from([-from.y, from.x, from.z]) } else { before };
                assert!((after - expected).size() < 0.01, "{kind:?} {coordinate_system:?}: {after:?} {expected:?}");
            }
        }

        place_repeats(&mut world.commands(), &mut actor, std::iter::empty(), Vec3::ZERO);
        fill_repeats(std::slice::from_ref(&actor), &mut slots, |_| View::default());
        assert!(!slots[0].shown.seen);
        assert!(places(&slots[0].shown).iter().all(Vec::is_empty));

        place_repeats(&mut world.commands(), &mut actor, [bone].into_iter(), Vec3::ZERO);
        fill_repeats(std::slice::from_ref(&actor), &mut slots, |_| View::default());
        assert_eq!(slots[0].shown.parent, copy);
        assert_eq!(places(&slots[0].shown), repeated);
        actor.turn.seen = false;
        fill_repeats(std::slice::from_ref(&actor), &mut slots, |_| View::default());
        assert!(!slots[0].shown.seen, "a hidden emitter hides its repeats");
        fill_repeats(&[], &mut slots, |_| View::default());
        assert!(slots.is_empty());
    }
}
