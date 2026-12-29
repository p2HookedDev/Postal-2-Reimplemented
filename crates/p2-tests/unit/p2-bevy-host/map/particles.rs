use super::*;
use super::sprites::drawn_location;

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
    use p2_particles::{EmitterProperties, EmitterSettings};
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
    let props = EmitterProperties { max_particles: 1, ..EmitterProperties::default() };
    let simulation = Emitter::new(EmitterSettings::default(), vec![props], 1);
    app.insert_resource(Particles { actors: vec![particle_actor(flash, parent, simulation, Vec::new())], ..Particles::default() });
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
        draws,
        objects: Vec::new(),
        cached_live: None,
        bounds: None,
        zone_box: None,
        overlay: None,
        name: String::new(),
        zone_seen: true,
        drawn: true,
        born: std::time::Instant::now(),
        peak: 0,
        frames: ParticleFrames::default(),
        turn: Turn::default(),
        puddle_seed: None,
        liquid: None,
        fluid: None,
        burning: false,
        tag: p2_unreal::NameId::NONE,
        removal: Removal::Running,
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
    let draw = EmitterDraw { disabled: false, mesh_reach: None, pending_model: None, name: String::new(), texture: None };
    let props = EmitterProperties {
        max_particles: 4,
        automatic_initial_spawning: false,
        initial_particles_per_second: 1000.0,
        particles_per_second: 1000.0,
        acceleration: [0.0, 0.0, -300.0].into(),
        ..EmitterProperties::default()
    };
    let look = EmitterLook { parent, order: 0, image: Handle::default(), props: props.clone(), name: String::new(), fogless: false };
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
        let draw = EmitterDraw { disabled: false, mesh_reach: None, pending_model: None, name: String::new(), texture: None };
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
