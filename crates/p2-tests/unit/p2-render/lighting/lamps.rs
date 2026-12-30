use super::*;
use super::bake::lamp_record;
use p2_render_cpu::LightEffect;
use crate::effects::particle_draw::sprites::emitter_light;
use crate::gpu::shaders::shader_const;

include!("../effects/particle_draw/light/support.rs");

#[test]
fn the_lamp_sum_adds_the_lamps_in_range_by_their_falloff() {
    let placed = |color: Vec3, spot| Placed { number: 0, strength: color.element_sum(), color, falloff: LampFalloff { range: 100.0, spot } };
    let (red, blue, down) = (placed(Vec3::X, None), placed(Vec3::Z, None), placed(Vec3::Y, Some((Vec3::NEG_Y, 0.5))));
    let lamps = [(Vec3::ZERO, &red), (Vec3::new(500.0, 0.0, 0.0), &blue), (Vec3::new(0.0, 100.0, 0.0), &down)];
    let open = |_: Vec3| true;
    assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::ZERO, open), Vec3::X);
    let half = lamp_sum(lamps.iter().copied(), Vec3::new(50.0, 0.0, 0.0), open);
    assert!((half - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-6, "{half}");
    let under = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), open);
    assert!((under - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-6, "{under}");
    assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 0.0, 300.0), open), Vec3::ZERO);
    let walled = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), |at: Vec3| at != Vec3::ZERO);
    assert!((walled - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-6, "{walled}");
}

#[test]
fn a_lamp_falls_off_as_half_the_retail_point_light_curve() {
    let light = MeshLight { radius: 7.0, ..MeshLight::default() };
    let range = light.world_radius();
    for step in 1..10 {
        let distance = range * step as f32 / 10.0;
        let retail = light.sample_intensity(p2_math::Vector::new(distance, 0.0, 0.0), p2_math::Vector::new(-1.0, 0.0, 0.0));
        let lamp = LampFalloff { range, spot: None }.at_point(Vec3::new(distance, 0.0, 0.0));
        assert!((2.0 * lamp - retail).abs() < 1e-5, "{distance}: {lamp} {retail}");
    }
}

#[test]
fn a_spot_is_placed_looking_along_its_rotation_and_a_point_light_unturned() {
    let origin = Vec3::new(5.0, -2.0, 1.0);
    let point = MeshLight { location: p2_math::Vector::new(10.0, 20.0, 30.0), rotation: p2_math::Rotator { pitch: -8000, yaw: 12000, roll: 0 }, ..MeshLight::default() };
    let spot = MeshLight { effect: LightEffect::Spotlight, ..point };
    let at = Vec3::from(p2_bevy_assets::to_bevy(point.location)) + origin;
    assert_eq!(place(&point, origin), Transform::from_translation(at));
    let along = Vec3::from(p2_bevy_assets::to_bevy(spot.rotation.vector())).normalize();
    let placed = place(&spot, origin);
    assert!(placed.translation == at && placed.forward().as_vec3().distance(along) < 1e-5, "{placed:?}");
}

#[test]
fn a_box_as_small_as_a_point_gets_the_points_light_and_a_box_the_most_of_its_points() {
    let spot = LampFalloff { range: 500.0, spot: Some((Vec3::new(0.3, -0.9, 0.1).normalize(), 0.6)) };
    for falloff in [LampFalloff { spot: None, ..spot }, spot] {
        for point in [Vec3::new(40.0, -300.0, 20.0), Vec3::new(200.0, -100.0, -50.0), Vec3::new(0.0, 450.0, 0.0), Vec3::new(600.0, 0.0, 0.0)] {
            assert!((falloff.at_box(point, point) - falloff.at_point(point)).abs() < 1e-5, "{point}");
            let (low, high) = (point - Vec3::splat(30.0), point + Vec3::splat(30.0));
            let most = (0..27).map(|at| falloff.at_point(low + Vec3::new((at % 3) as f32, (at / 3 % 3) as f32, (at / 9) as f32) * 30.0)).fold(0.0, f32::max);
            assert!(falloff.at_box(low, high) >= most, "{point}");
        }
    }
    let down = LampFalloff { range: 1000.0, spot: Some((Vec3::NEG_Y, 0.8)) };
    let (low, high) = (Vec3::new(60.0, -120.0, -20.0), Vec3::new(140.0, -40.0, 20.0));
    assert!(down.at_point((low + high) * 0.5) == 0.0 && down.at_box(low, high) > 0.0, "the cone misses the box's middle but meets its edge");
}

#[test]
fn the_lamp_level_sets_the_atlas_side() {
    let table: Vec<u32> = (0..=4).map(atlas_side).collect();
    assert_eq!(table, [0, 4096, 4096, 8192, 8192]);
    assert_eq!(atlas_side(9), atlas_side(4));
}

#[test]
fn the_shader_reads_the_lamp_size_level_where_the_material_writes_it() {
    assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_loop.wesl")), "LAMP_SIZE_SHIFT"), f64::from(crate::world::material_class::LEVEL_SHIFT_LAMP_SIZE));
}

#[test]
fn a_lamps_record_holds_its_place_radius_and_colour() {
    let light = MeshLight { location: p2_math::Vector::new(100.0, 200.0, 300.0), radius: 64.0, ..MeshLight::default() };
    let record = lamp_record(&light, 1.0, Vec3::new(1.0, 2.0, 3.0), None);
    let at = Vec3::from(p2_bevy_assets::to_bevy(light.location)) + Vec3::new(1.0, 2.0, 3.0);
    assert_eq!((record.position, record.radius), (at, light.world_radius()));
    assert_eq!(record.color, Vec3::from(linear_light(light.color(1.0))));
    assert_eq!(record.source_size, light.world_radius() * crate::lighting::lamp_size::LAMP_SOURCE_SHARE);
    assert_eq!((record.spot_axis, record.spot_scale, record.spot_offset), (Vec3::ZERO, 0.0, 0.0));
    let crowned = lamp_record(&MeshLight { corona: 160.0, ..light }, 1.0, Vec3::ZERO, Some(30.0));
    assert_eq!(crowned.source_size, crate::lighting::lamp_size::lamp_size(light.world_radius(), Some(160.0), None));
    assert_eq!((record.shadow_size, crowned.shadow_size), (crate::lighting::lamp_size::shadow_size(light.world_radius(), light.brightness, 0.0, None), 30.0));
}

#[test]
fn a_spots_record_holds_its_direction_and_cone() {
    let light = MeshLight { effect: LightEffect::Spotlight, cone: 128, ..MeshLight::default() };
    let record = lamp_record(&light, 1.0, Vec3::ZERO, None);
    assert_eq!(record.radius, light.world_radius());
    let along = Vec3::from(p2_bevy_assets::to_bevy(light.rotation.vector())).normalize();
    assert!(record.spot_axis.distance(along) < 1e-5);
    assert!((record.spot_scale - 2.0).abs() < 1e-5 && (record.spot_offset + 1.0).abs() < 1e-5, "{} {}", record.spot_scale, record.spot_offset);
}

#[test]
fn suns_dynamic_and_special_lights_are_not_lamps() {
    assert!(is_lamp(&MeshLight::default()));
    assert!(!is_lamp(&MeshLight { dynamic: true, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { special_lit: true, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { effect: LightEffect::Sunlight, ..MeshLight::default() }));
    assert!(!is_lamp(&MeshLight { brightness: 0.0, ..MeshLight::default() }));
}

#[test]
fn a_finished_lamp_bake_is_used_before_the_next_edit_and_dropped_with_its_map_or_mode() {
    use bevy::ecs::{system::SystemState, world::World};
    use p2_host::settings::MODERN_SHADOW_QUALITY;

    AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let level = || StaticCollision {
        model: Model { root_outside: true, ..Model::default() },
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: p2_collision::MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    let collision = Arc::new(level());
    let environment = Arc::new(LightEnvironment::new([(1, MeshLight::default())].into_iter().collect(), vec![[0.0; 3]], 1.0));
    let shown = || ShownScene { lighting: Some(environment.clone()), ..ShownScene::default() };
    let mut world = World::new();
    world.insert_resource(Settings::read(|query| match query {
        MODERN_GRAPHICS => "True".to_owned(),
        MODERN_SHADOW_QUALITY => "0".to_owned(),
        _ => String::new(),
    }));
    world.insert_resource(shown());
    world.insert_resource(LevelCollision(Some(collision.clone())));
    world.init_resource::<FixedPlacements>();
    world.init_resource::<LampAtlas>();
    world.init_resource::<LampSky>();
    world.init_resource::<LampClock>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<Assets<ShaderBuffer>>();

    let mut state = SystemState::<(
        Res<Settings>, Option<Res<ShownScene>>, Option<Res<LevelCollision>>, Option<Res<FixedPlacements>>, ResMut<LampAtlas>, ResMut<LampSky>, Local<LampJob>,
        ResMut<Assets<Image>>, ResMut<Assets<ShaderBuffer>>, Commands, ResMut<LampClock>, Query<Entity, With<Lamp>>, Option<Res<CompilingPipelines>>,
    )>::new(&mut world);
    let mut follow = |world: &mut World, prepare: &dyn Fn(&mut LampJob)| {
        let (settings, shown, level, placements, atlas, sky, mut job, images, buffers, commands, clock, lamps, compiling) = state.get_mut(world).unwrap();
        prepare(&mut job);
        follow_lamps(settings, shown, level, placements, atlas, sky, job, images, buffers, commands, clock, lamps, compiling);
        state.apply(world);
        let job = state.get_mut(world).unwrap().6;
        (job.removed, job.task.is_some())
    };
    let edit = |world: &mut World| {
        let mut placements = world.resource_mut::<FixedPlacements>();
        Arc::make_mut(&mut placements.removed).count += 1;
        placements.removed.clone()
    };
    let finish = |job: &mut LampJob, removed: &Arc<RemovedCasters>| {
        job.key = Some((Arc::as_ptr(&environment).addr(), Arc::as_ptr(&collision).addr(), 0));
        job.schedule(environment.clone(), collision.clone(), &shown(), 0, removed.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !job.task.as_ref().unwrap().is_finished() {
            assert!(std::time::Instant::now() < deadline, "lamp bake did not finish");
            std::thread::yield_now();
        }
    };
    let lamps = |world: &mut World| world.query_filtered::<(), With<Lamp>>().iter(world).count();

    for bake in ["first", "later"] {
        let baked = edit(&mut world);
        edit(&mut world);
        let latest = edit(&mut world);
        assert_eq!(follow(&mut world, &|job| finish(job, &baked)), (baked.count, false), "{bake} bake");
        assert_eq!(lamps(&mut world), 1, "{bake} bake");
        assert_eq!(follow(&mut world, &|_| {}).0, latest.count, "{bake} bake");
    }

    let baked = edit(&mut world);
    let latest = edit(&mut world);
    world.insert_resource(LevelCollision(Some(Arc::new(level()))));
    assert_eq!(follow(&mut world, &|job| finish(job, &baked)).0, latest.count);

    world.insert_resource(Settings::read(|_| String::new()));
    let (_, waiting) = follow(&mut world, &|job| finish(job, &baked));
    assert!(!waiting);
    assert_eq!(lamps(&mut world), 0);
}

fn add_lamp(sprite: &mut LitSprite) {
    let light = MeshLight { location: [200.0, 0.0, 0.0].into(), radius: 15.0, ..MeshLight::default() };
    let world = sprite.app.world_mut();
    let environment = world.resource::<ShownScene>().lighting.clone().expect("a lit scene");
    let zone = ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: None };
    spawn_lamp(&mut world.commands(), 0, &light, &environment, Vec3::ZERO, zone);
    world.flush();
}

fn remove_lamps(sprite: &mut LitSprite) {
    let world = sprite.app.world_mut();
    let lamps: Vec<Entity> = world.query_filtered::<Entity, With<Lamp>>().iter(world).collect();
    for lamp in lamps {
        world.despawn(lamp);
    }
}

fn light_at(sprite: &mut LitSprite, place: Option<[f32; 3]>) -> Option<Vec3> {
    let here = Vec3::from(p2_bevy_assets::to_bevy(place?));
    let world = sprite.app.world_mut();
    let mut lamps = world.query::<(&Transform, &Placed)>();
    Some(emitter_light(AMBIENT, lamp_sum(lamps.iter(world).map(|(at, placed)| (at.translation, placed)), here, |_| true)))
}

#[test]
fn a_still_sprite_lit_before_the_lamps_were_made_takes_them_on_its_next_frame_in_view() {
    for frames_away in [0, 2] {
        let mut sprite = LitSprite::new(modern());
        for _ in 0..2 {
            assert_eq!(sprite.frame(IN_VIEW, HERE), Some(AMBIENT));
        }
        add_lamp(&mut sprite);
        let lit = light_at(&mut sprite, HERE);
        assert_ne!(lit, Some(AMBIENT), "the lamp reaches it");
        for _ in 0..frames_away {
            assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
        }
        assert_eq!(sprite.frame(IN_VIEW, HERE), lit, "{frames_away} frames away");
    }
}

#[test]
fn a_still_sprite_loses_a_removed_lamp_on_its_next_frame_in_view() {
    for frames_away in [0, 2] {
        let mut sprite = LitSprite::new(modern());
        add_lamp(&mut sprite);
        let lit = light_at(&mut sprite, HERE);
        for _ in 0..2 {
            assert_eq!(sprite.frame(IN_VIEW, HERE), lit);
        }
        remove_lamps(&mut sprite);
        for _ in 0..frames_away {
            assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
        }
        assert_eq!(sprite.frame(IN_VIEW, HERE), Some(AMBIENT), "{frames_away} frames away");
    }
}

#[test]
fn a_still_sprite_follows_a_moved_or_recolored_lamp_with_no_change_in_count() {
    let mut sprite = LitSprite::new(modern());
    add_lamp(&mut sprite);
    let start = light_at(&mut sprite, HERE);
    assert_eq!(sprite.frame(IN_VIEW, HERE), start);
    let world = sprite.app.world_mut();
    let mut lamps = world.query_filtered::<&mut Transform, With<Lamp>>();
    lamps.single_mut(world).unwrap().translation *= 0.5;
    let closer = light_at(&mut sprite, HERE);
    assert_ne!(closer, start);
    assert_eq!(sprite.frame(IN_VIEW, HERE), closer);
    let world = sprite.app.world_mut();
    let mut lamps = world.query_filtered::<&mut Placed, With<Lamp>>();
    lamps.single_mut(world).unwrap().color *= 0.25;
    let dimmer = light_at(&mut sprite, HERE);
    assert_ne!(dimmer, closer);
    assert_eq!(sprite.frame(IN_VIEW, HERE), dimmer);
}

#[test]
fn a_still_sprite_does_not_keep_a_lamp_removed_while_lighting_was_off() {
    let mut sprite = LitSprite::new(modern());
    add_lamp(&mut sprite);
    let lit = light_at(&mut sprite, HERE);
    assert_ne!(lit, Some(AMBIENT));
    assert_eq!(sprite.frame(IN_VIEW, HERE), lit);
    sprite.app.insert_resource(Settings::read(|_| String::new()));
    remove_lamps(&mut sprite);
    for _ in 0..4 {
        assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
    }
    sprite.app.insert_resource(modern());
    assert_eq!(sprite.frame(IN_VIEW, HERE), Some(AMBIENT));
}

#[test]
fn unchanged_lamps_are_summed_again_only_after_30_frames_or_past_16_units() {
    let mut sprite = LitSprite::new(modern());
    add_lamp(&mut sprite);
    let [start, near, far] = [0.0, 16.0, 33.0].map(|x| light_at(&mut sprite, Some([x, 0.0, 0.0])));
    assert!(start != near && near != far, "each place has its own light");
    assert_eq!(sprite.frame(IN_VIEW, HERE), start);
    for frame in 1..30 {
        assert_eq!(sprite.frame(IN_VIEW, Some([16.0, 0.0, 0.0])), start, "frame {frame}");
    }
    assert_eq!(sprite.frame(IN_VIEW, Some([16.0, 0.0, 0.0])), near, "after 30 frames");
    assert_eq!(sprite.frame(IN_VIEW, Some([33.0, 0.0, 0.0])), far, "17 units on");
}
