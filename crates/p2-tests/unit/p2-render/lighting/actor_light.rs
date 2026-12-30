use super::*;
use bevy::asset::AssetId;

fn light(x: f32, color: f32) -> HardwareLightUniform {
    HardwareLightUniform {
        position: Vec4::new(x, 0.0, 0.0, 500.0),
        direction: Vec3::new(0.0, -1.0, 0.0),
        kind: 0,
        color: Vec4::new(color, color, color, 0.0),
        attenuation: Vec4::new(1.0, 0.0, 0.0, 0.0),
    }
}

fn lighting(ambient: f32, lights: &[HardwareLightUniform]) -> SkinnedLighting {
    let mut out = SkinnedLighting { ambient: Vec3::splat(ambient), count: lights.len() as u32, lights: [HardwareLightUniform::default(); MAX_HARDWARE_LIGHTS] };
    for (slot, light) in out.lights.iter_mut().zip(lights) {
        *slot = *light;
    }
    out
}

fn light_world(zone_ambients: Vec<[f32; 3]>) -> bevy::ecs::world::World {
    let mut world = bevy::ecs::world::World::new();
    let environment = LightEnvironment { lights: FxHashMap::default(), zone_ambients, level_brightness: 1.0, suns: Vec::new(), zone_suns: Vec::new(), sun: None, terrain: Vec::new() };
    world.insert_resource(ShownScene { lighting: Some(Arc::new(environment)), ..ShownScene::default() });
    let collision = StaticCollision {
        model: crate::world::view::two_zone_model(),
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
    world.insert_resource(LevelCollision(Some(Arc::new(collision))));
    world.init_resource::<Time>();
    world.init_resource::<FrameFacts>();
    world.init_resource::<Assets<Mesh>>();
    world.init_resource::<Assets<StandardMaterial>>();
    world.init_resource::<Assets<MeshLitMaterial>>();
    world.init_resource::<Assets<BlendedMaterial>>();
    world.init_resource::<Assets<ActorLitMaterial>>();
    world.init_resource::<AnimatedMaterials>();
    world.init_resource::<ActorLitLooks>();
    world
}

#[test]
fn an_actor_is_lit_from_the_frame_on_its_entity() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = light_world(vec![[0.5; 3]; 3]);
    let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: [0; 3].into(), glow: 0 };
    let lit = || ActorLit::new(ObjectId::from_index(1), 4, 10.0, Shading::Tint);
    let placed = world.spawn((lit(), ActorFrame { place: Some(place), base: None }, Mesh3d::default())).id();
    let unplaced = world.spawn((lit(), Mesh3d::default())).id();
    world.run_system_once(light_actors::<()>).expect("the light system runs");
    assert!(world.get::<MeshMaterial3d<ActorLitMaterial>>(placed).is_some());
    assert!(world.get::<MeshMaterial3d<ActorLitMaterial>>(unplaced).is_none());
    assert_eq!(world.get::<ActorLightCache>(placed).and_then(|cache| cache.lit), Some(place));
    assert_eq!(world.get::<ActorLightCache>(unplaced).and_then(|cache| cache.lit), None);
}

#[test]
fn a_hidden_actor_keeps_its_light_until_shown_then_takes_the_new_light_at_once() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = light_world(vec![[0.5; 3], [0.1; 3], [0.9; 3]]);
    let at = |z: f32| ActorPlace { location: [0.0, 0.0, z].into(), rotation: [0; 3].into(), glow: 0 };
    let root = world.spawn(Visibility::Inherited).id();
    let actor = world.spawn((ActorLit::new(ObjectId::from_index(1), 4, 10.0, Shading::Tint), ActorFrame { place: Some(at(50.0)), base: None }, Mesh3d::default(), ChildOf(root))).id();
    world.run_system_once(light_actors::<()>).expect("the light system runs");
    let first = world.get::<ActorLightFade>(actor).and_then(|fade| fade.target).expect("lit once");

    world.entity_mut(root).insert(Visibility::Hidden);
    world.entity_mut(actor).insert(ActorFrame { place: Some(at(-50.0)), base: None });
    world.run_system_once(light_actors::<()>).expect("the light system runs");
    let cache = world.get::<ActorLightCache>(actor).expect("a cache");
    assert_eq!((cache.lit, cache.unseen), (Some(at(50.0)), true));

    world.entity_mut(root).insert(Visibility::Inherited);
    world.run_system_once(light_actors::<()>).expect("the light system runs");
    let (cache, fade) = (world.get::<ActorLightCache>(actor).expect("a cache"), world.get::<ActorLightFade>(actor).expect("a fade"));
    assert_eq!((cache.lit, cache.unseen), (Some(at(-50.0)), false));
    let target = fade.target.expect("relit");
    assert_ne!(target.ambient, first.ambient);
    assert!(fade.look.is_some(), "its material");
    assert_eq!(world.get::<ActorLightRecord>(actor).map(|record| record.lighting), Some(target));
}

#[test]
fn actors_of_one_look_share_one_material_and_keep_their_own_light() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = light_world(vec![[0.5; 3], [0.1; 3], [0.9; 3]]);
    let at = |z: f32| ActorPlace { location: [0.0, 0.0, z].into(), rotation: [0; 3].into(), glow: 0 };
    let look = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let actors: Vec<_> = [50.0, -50.0].map(|z| world.spawn((ActorLit::new(ObjectId::from_index(1), 4, 10.0, Shading::Tint), ActorFrame { place: Some(at(z)), base: None }, Mesh3d::default(), MeshMaterial3d(look.clone()))).id()).into();
    world.run_system_once(light_actors::<()>).expect("the light system runs");
    let material = |entity| world.get::<MeshMaterial3d<ActorLitMaterial>>(entity).map(|material| material.0.id());
    assert!(material(actors[0]).is_some() && material(actors[0]) == material(actors[1]));
    assert_eq!(world.resource::<Assets<ActorLitMaterial>>().len(), 1);
    let record = |entity| world.get::<ActorLightRecord>(entity).map(|record| record.lighting.ambient);
    assert_ne!(record(actors[0]), record(actors[1]));
}

#[test]
fn identical_lighting_unchanged() {
    let shown = lighting(0.2, &[light(0.0, 0.5), light(200.0, 0.3)]);
    assert_eq!(blend_lighting(&shown, &shown, 0.1), shown);
}

#[test]
fn a_point_sphere_is_centred_on_the_points_box_and_reaches_its_corners() {
    assert_eq!(points_sphere(&[[-1.0, 6.0, 2.0], [3.0, 0.0, 14.0], [1.0, 3.0, 8.0]]), ([1.0, 3.0, 8.0], 7.0));
    assert_eq!(points_sphere(&[]), ([0.0; 3], 0.0));
}

#[test]
fn blend_converges_to_target() {
    let (mut shown, target) = (lighting(0.1, &[light(0.0, 0.2)]), lighting(0.6, &[light(3.0, 0.9)]));
    let next = blend_lighting(&shown, &target, 0.5);
    assert!((next.ambient.x - 0.35).abs() < 1e-6);
    assert_eq!(next.count, 1);
    for _ in 0..200 {
        shown = blend_lighting(&shown, &target, 0.1);
    }
    assert_eq!(shown, target);
}

#[test]
fn new_light_fades_in() {
    let (shown, target) = (lighting(0.2, &[]), lighting(0.2, &[light(100.0, 1.0)]));
    let next = blend_lighting(&shown, &target, 0.25);
    assert_eq!(next.count, 1);
    assert!((next.lights[0].color.x - 0.25).abs() < 1e-6);
    assert_eq!(next.lights[0].position, target.lights[0].position);
}

#[test]
fn dropped_light_fades_out() {
    let (shown, target) = (lighting(0.2, &[light(0.0, 1.0)]), lighting(0.2, &[light(100.0, 1.0)]));
    let mut next = blend_lighting(&shown, &target, 0.25);
    assert_eq!(next.count, 2);
    assert!((next.lights[0].color.x - 0.25).abs() < 1e-6);
    assert!((next.lights[1].color.x - 0.75).abs() < 1e-6);
    assert_eq!(next.lights[1].position, shown.lights[0].position);
    for _ in 0..100 {
        next = blend_lighting(&next, &target, 0.25);
    }
    assert_eq!(next, target);
}

#[test]
fn fade_without_light_starts_at_target() {
    let target = lighting(0.4, &[light(0.0, 0.5)]);
    assert_eq!(fade_step(None, None, &target, 0.1, std::convert::identity), LightFade { shown: target, arrived: true, write: false });
}

#[test]
fn fade_at_target_writes_nothing() {
    let target = lighting(0.4, &[light(0.0, 0.5)]);
    assert_eq!(fade_step(Some(&target), Some(&target), &target, 0.1, std::convert::identity), LightFade { shown: target, arrived: true, write: false });
}

#[test]
fn fade_arrival_writes_an_unseen_difference() {
    let (target, drawn) = (lighting(0.4, &[light(0.0, 0.5)]), lighting(0.4 + 0.5 / 255.0, &[light(0.0, 0.5)]));
    assert_eq!(fade_step(Some(&drawn), Some(&target), &target, 0.1, std::convert::identity), LightFade { shown: target, arrived: true, write: true });
}

#[test]
fn fade_skips_an_unseen_step() {
    let (start, target) = (lighting(0.2, &[light(0.0, 0.5)]), lighting(0.8, &[light(0.0, 0.5)]));
    let fade = fade_step(Some(&start), Some(&start), &target, 0.001, std::convert::identity);
    assert!(!fade.arrived && !fade.write);
    assert!((fade.shown.ambient.x - 0.2006).abs() < 1e-6);
}

#[test]
fn fade_writes_a_visible_step() {
    let (start, target) = (lighting(0.2, &[light(0.0, 0.5)]), lighting(0.8, &[light(0.0, 0.5)]));
    let fade = fade_step(Some(&start), Some(&start), &target, 0.5, std::convert::identity);
    assert!(!fade.arrived && fade.write);
    assert!((fade.shown.ambient.x - 0.5).abs() < 1e-6);
}

#[test]
fn fade_arrives_in_bounded_steps() {
    let target = lighting(0.8, &[light(3.0, 0.9)]);
    let (mut drawn, mut shown) = (Some(lighting(0.2, &[light(0.0, 0.2)])), None);
    let step = settle_step(1.0 / 60.0, LIGHT_SETTLE_SECONDS);
    let arrived_after = (1..=300).find(|_| {
        let fade = fade_step(drawn.as_ref(), shown.as_ref(), &target, step, std::convert::identity);
        shown = Some(fade.shown);
        if fade.write {
            drawn = Some(fade.shown);
        }
        fade.arrived
    });
    assert!(arrived_after.is_some());
    assert_eq!(drawn, Some(target));
    assert_eq!(fade_step(drawn.as_ref(), shown.as_ref(), &target, step, std::convert::identity), LightFade { shown: target, arrived: true, write: false });
}

fn map_light(effect: LightEffect, brightness: f32, x: f32) -> MeshLight {
    MeshLight { light_type: p2_render_cpu::LightType::Steady, effect, brightness, location: Vector::from([x, 0.0, 0.0]), ..MeshLight::default() }
}

#[test]
fn a_baked_static_mesh_takes_only_the_lights_its_colours_do_not_hold() {
    let plain = MeshLight::default();
    let baked = LightPick { special_lit: false, baked: true };
    assert!(!baked.takes(&plain));
    assert!(baked.takes(&MeshLight { dynamic: true, ..plain }) && baked.takes(&MeshLight { changed: true, ..plain }));
    assert!(LightPick::PLAIN.takes(&plain));
    assert!(!LightPick::PLAIN.takes(&MeshLight { special_lit: true, dynamic: true, ..plain }));
}

#[test]
fn the_brightest_sun_is_picked_and_none_without_sun() {
    let lights = [map_light(LightEffect::None, 255.0, 1.0), map_light(LightEffect::Sunlight, 64.0, 2.0), map_light(LightEffect::Sunlight, 200.0, 3.0), map_light(LightEffect::Sunlight, 100.0, 4.0)];
    let (picked, sun) = brightest_sun(&lights, 1.0).expect("a sun");
    assert_eq!(<[f32; 3]>::from(picked.location), [3.0, 0.0, 0.0]);
    assert_eq!(sun.kind, HardwareKind::Directional);
    let baked = picked.color(1.0);
    assert!((sun.color[0] - 0.875 * baked[0]).abs() < 1e-6);
    assert!(brightest_sun(&lights[..1], 1.0).is_none());
    assert!(brightest_sun(&[] as &[MeshLight], 1.0).is_none());
}

fn open_level(meshes: Vec<p2_collision::MeshCollision>) -> StaticCollision {
    let meshes: Vec<_> = meshes.into_iter().map(Arc::new).collect();
    StaticCollision {
        model: Model::default(),
        terrains: Vec::new(),
        mesh_set: p2_collision::MeshSet::new(&meshes),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        meshes,
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    }
}

fn wall_at(x: f32) -> p2_collision::MeshCollision {
    let [a, b, c, d] = [[x, -1000.0, -1000.0], [x, 1000.0, -1000.0], [x, 1000.0, 1000.0], [x, -1000.0, 1000.0]];
    p2_collision::MeshCollision::placed([[a, b, c], [a, c, d], [c, b, a], [d, c, a]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO)
}

fn floor_at(z: f32) -> p2_collision::MeshCollision {
    let [a, b, c, d] = [[-1000.0, -1000.0, z], [1000.0, -1000.0, z], [1000.0, 1000.0, z], [-1000.0, 1000.0, z]];
    p2_collision::MeshCollision::placed([[a, b, c], [a, c, d], [c, b, a], [d, c, a]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO)
}

#[test]
fn a_wall_before_the_weapon_leaves_it_less_room() {
    let reach = weapon_reach(&open_level(vec![wall_at(30.0)]), Vector::ZERO, &[Vector::new(40.0, 0.0, 0.0)]);
    assert!((reach.free - 22.0).abs() < 0.5, "{reach:?}");
    assert!((reach.reach - reach.free - 10.0).abs() < 0.5, "{reach:?}");
}

#[test]
fn the_light_at_the_eye_ramps_up_from_nothing_as_the_weapon_touches_a_wall() {
    let level = open_level(vec![wall_at(30.0)]);
    let touching = weapon_reach(&level, Vector::ZERO, &[Vector::new(30.5, 0.0, 0.0)]);
    assert!((touching.reach - touching.free - 0.5).abs() < 0.25, "{touching:?}");
    assert_eq!(weapon_reach(&level, Vector::ZERO, &[Vector::new(29.5, 0.0, 0.0)]), WeaponReach { reach: 0.0, free: f32::MAX });
}

#[test]
fn a_wall_only_one_side_of_the_weapon_passes_counts_by_that_side_alone() {
    let side = Vector::new(10.0, 40.0, 0.0);
    let reach = weapon_reach(&open_level(vec![wall_at(8.0)]), Vector::ZERO, &[Vector::new(0.0, 40.0, 0.0), side]);
    let span = side.dot(side).sqrt();
    assert!((reach.free - (span * 0.8 - 8.0)).abs() < 0.5, "{reach:?}");
    assert!((reach.reach - reach.free - span * 0.2).abs() < 0.5, "{reach:?}");
}

#[test]
fn an_open_level_leaves_the_weapon_all_the_room() {
    let reach = weapon_reach(&open_level(Vec::new()), Vector::ZERO, &[Vector::new(40.0, 0.0, 0.0)]);
    assert_eq!(reach, WeaponReach { reach: 0.0, free: f32::MAX });
}

#[test]
fn the_weapon_traces_to_its_own_box_not_to_its_sphere() {
    let points = weapon_points(Some([Vec3::splat(-5.0), Vec3::splat(5.0)]), Vector::new(40.0, 0.0, 0.0), Rotator::ZERO, 20.0);
    assert_eq!(weapon_reach(&open_level(vec![floor_at(-12.0)]), Vector::ZERO, &points).free, f32::MAX);
}

#[test]
fn the_weapons_box_turns_with_it() {
    let quarter = Rotator { pitch: 0, yaw: 16384, roll: 0 };
    let points = weapon_points(Some([Vec3::new(-30.0, -2.0, -2.0), Vec3::new(30.0, 2.0, 2.0)]), Vector::ZERO, quarter, 0.0);
    assert!(points[1..].iter().all(|p| p.x.abs() < 2.5 && p.y.abs() > 27.5), "{points:?}");
}

#[test]
fn the_room_eases_toward_an_open_level_and_arrives() {
    let far = 51.0;
    let (walled, open) = (WeaponReach { reach: 30.0, free: 22.0 }, WeaponReach { reach: 0.0, free: f32::MAX });
    let (half, arrived) = ease_reach(walled, open, far, 0.5);
    assert!(!arrived);
    assert_eq!((half.free, half.reach - half.free), (22.0 + (far - 22.0) * 0.5, 4.0));
    assert_eq!(ease_reach(half, open, far, 1.0), (WeaponReach { reach: far, free: far }, true));
}

#[test]
fn a_first_room_starts_where_it_is() {
    let walled = WeaponReach { reach: 30.0, free: 22.0 };
    assert_eq!(ease_reach(walled, walled, 51.0, 0.1), (walled, true));
}

#[test]
fn the_weapon_takes_its_glow_as_the_retail_path_does() {
    let environment = Arc::new(LightEnvironment::new(FxHashMap::default(), vec![[0.1, 0.2, 0.3]], 1.0));
    let level = open_level(Vec::new());
    for glow in [0, 40, 255] {
        let glow = ambient_glow(glow, 1.0);
        let lighting = view_model_lighting(&environment, &MapLights::new(&environment), &level, Vec3::ZERO, Vector::ZERO, glow);
        assert_eq!(lighting.ambient, Vec3::from(environment.ambient(0, glow)), "{glow}");
    }
    assert_eq!(environment.ambient(0, 0.25), actor_ambient([0.1, 0.2, 0.3], 0.25));
}

#[test]
fn the_mark_follows_the_canvas_below_its_slot() {
    use crate::world::components::{FIRST_OVERLAY_LAYER, OVERLAY_LIGHT_LAYER};
    let slot = RenderLayers::none().with(FIRST_OVERLAY_LAYER + 71);
    let below = &[1, 4, 71];
    assert_eq!(overlay_mark(Some(&slot), &[]), OverlayMark::WorldLit);
    assert_eq!(overlay_mark(Some(&slot), below), OverlayMark::Flat);
    assert_eq!(overlay_mark(Some(&RenderLayers::layer(FIRST_OVERLAY_LAYER)), below), OverlayMark::WorldLit);
    assert_eq!(overlay_mark(Some(&RenderLayers::layer(OVERLAY_LIGHT_LAYER)), below), OverlayMark::Scene);
    assert_eq!(overlay_mark(Some(&RenderLayers::layer(0)), below), OverlayMark::Scene);
    assert_eq!(overlay_mark(None, below), OverlayMark::Scene);
}

#[test]
fn only_an_overlay_material_keys_the_overlay_shader() {
    let keyed = |mark: OverlayMark| SkyKey::from(&HardwareLighting { overlay: mark != OverlayMark::Scene, ..HardwareLighting::default() }).overlay;
    assert!(keyed(OverlayMark::Flat) && keyed(OverlayMark::WorldLit) && !keyed(OverlayMark::Scene));
    assert!(!SkyKey::from(&HardwareLighting::default()).overlay);
}

#[test]
fn the_shader_reads_the_overlay_mark_and_the_poke_span_by_the_same_numbers() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/actor_light.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "OVERLAY_WORLD_LIT"), f64::from(OverlayMark::WorldLit as u32));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "POKE_SPAN"), 16.0);
}

fn shader_glow(tag: u32) -> f32 {
    let held = tag >> GLOW_TAG_SHIFT;
    if held == 0 { 0.0 } else { GLOW_MIDDLE + GLOW_SWING * (held as f32 - 32768.0) / 32767.0 }
}

#[test]
fn the_glow_tag_keeps_the_projector_bits_and_reads_back_in_the_shader() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/glow.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "GLOW_TAG_SHIFT"), f64::from(GLOW_TAG_SHIFT));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "GLOW_MIDDLE") as f32, GLOW_MIDDLE);
    assert_eq!(crate::gpu::shaders::shader_const(shader, "GLOW_SWING") as f32, GLOW_SWING);
    assert_eq!(shader_glow(0), 0.0);
    assert_eq!(glow_tag(0x8000_000b, None), 0xb);
    for time in [0.0, 0.5, 1.0, 2.0, 7.3] {
        let glow = ambient_glow(255, time);
        let tag = glow_tag(0x8000_000b, Some(glow));
        assert_eq!(tag & 0xffff, 0xb, "{time}");
        assert!((shader_glow(tag) - glow).abs() < 1e-5, "{time}: {} against {glow}", shader_glow(tag));
    }
}

#[test]
fn the_modern_pickup_glow_option_drops_only_the_modern_pulse() {
    use p2_host::settings::{MODERN_GRAPHICS, MODERN_PICKUP_GLOW};
    let settings = |modern: &str, glow: &str| Settings::read(|query| match query {
        MODERN_GRAPHICS => modern.to_owned(),
        MODERN_PICKUP_GLOW => glow.to_owned(),
        _ => String::new(),
    });
    let time = 0.5;
    assert_eq!(shown_glow(255, time, Some(&settings("True", "0"))), 0.0);
    assert_eq!(shown_glow(255, time, Some(&settings("True", ""))), ambient_glow(255, time));
    assert_eq!(shown_glow(255, time, Some(&settings("False", "0"))), ambient_glow(255, time));
    assert_eq!(shown_glow(40, time, Some(&settings("True", "0"))), ambient_glow(40, time));
    assert_eq!(shown_glow(255, time, None), ambient_glow(255, time));
}

#[test]
fn glow_vertices_add_the_ambient_as_the_cpu_path_does() {
    let light = [VertexLight { rest: [10.25, 300.0, 0.0], tint: [255, 128, 3], alpha: 255 }, VertexLight { rest: [0.0, 77.7, 254.5], tint: [255; 3], alpha: 200 }];
    let zone = [0.2, 0.05, 0.6];
    let drawn = glow_vertices(&light, zone);
    let zone_tint = drawn.zone_tint.expect("a glowing mesh carries its zone and tint");
    for glow in [-0.05, 0.1, 0.25, ambient_glow(255, 0.3)] {
        for ((vertex, color), &[zr, zg, zb, packed]) in light.iter().zip(&drawn.color).zip(&zone_tint) {
            let packed = packed as u32;
            let tint = [packed >> 16, (packed >> 8) & 255, packed & 255].map(|c| c as f32);
            let ambient = [zr, zg, zb].map(|z| ((z + glow) * 255.0).floor().clamp(0.0, 255.0) * 0.5);
            let shaded = [0, 1, 2].map(|c| (color[c] + ambient[c] * tint[c] / 255.0).floor().clamp(0.0, 255.0) as u8);
            let [r, g, b, _] = vertex.with_ambient(hardware_ambient(actor_ambient(zone, glow)));
            assert_eq!(shaded, [r, g, b], "{glow}");
            assert_eq!(color[3], 1.0);
        }
    }
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(ActorLightRecord as "ActorLightRecord" in crate::gpu::shaders::LAYER_TYPES_FILE, { lighting, overlay, reach, free, glow });
    shader_layout!(SkinnedLighting as "Lighting" in crate::gpu::shaders::LAYER_TYPES_FILE, { ambient, count, lights });
    shader_layout!(HardwareLightUniform as "HardwareLight" in crate::gpu::shaders::LAYER_TYPES_FILE, { position, direction, kind, color, attenuation });
}

#[test]
fn canvas_attachments_use_the_light_bounds_of_the_matching_draw_in_both_modes() {
    use bevy::ecs::system::RunSystemOnce;
    use crate::world::components::FIRST_OVERLAY_LAYER;
    use p2_host::settings::MODERN_GRAPHICS;

    for modern in ["False", "True"] {
        let mut world = light_world(vec![[0.25; 3]; 3]);
        world.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { modern.to_owned() } else { String::new() }));
        let [base, part] = [1, 2].map(ObjectId::from_index);
        let layer = RenderLayers::layer(FIRST_OVERLAY_LAYER);
        let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow: 10 };
        let parts = [(0, 4.0), (1, 9.0)].map(|(call, radius)| {
            let body = ActorLit::new(base, 4, radius, Shading::Tint);
            world.spawn((body, ActorFrame { place: Some(place), base: None }, Mesh3d::default(), CanvasDrawn(call), layer.clone()));
            let lit = ActorLit::static_mesh(part, Arc::new(StaticMesh::default()), [1.0; 3].into(), Vector::ZERO);
            let frame = ActorFrame { place: Some(ActorPlace { glow: 42, ..place }), base: Some(LightBase::Canvas((base, call))) };
            world.spawn((lit, frame, Mesh3d::default(), CanvasDrawn(call + 1), layer.clone())).id()
        });
        world.run_system_once(light_actors::<With<CanvasDrawn>>).unwrap();
        for (entity, radius) in parts.into_iter().zip([4.0, 9.0]) {
            let lit = world.get::<ActorLit>(entity).unwrap();
            assert!(matches!(lit.shading, Shading::Tint));
            assert_eq!(lit.radius, radius);
            assert_eq!(world.get::<ActorLightCache>(entity).unwrap().lit.unwrap().glow, 42);
        }
    }
}

#[test]
fn a_canvas_attachment_drops_its_vertex_light_and_keeps_its_vertex_mask() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::mesh::VertexAttributeValues;
    use p2_assets::combiner::{Combine, Source, Stage, StageProgram};
    use crate::world::components::FIRST_OVERLAY_LAYER;
    use crate::world::shader_layers::{StageCoords, StageImages, StageRole, Staged};

    let shape = Arc::new(StaticMesh {
        positions: vec![[0.0; 3]; 3],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        alphas: [0, 51, 255].map(|alpha| [9, 9, 9, alpha]).to_vec(),
        ..Default::default()
    });
    let staged = |role, vertex_opacity| {
        let mut alpha = Combine::PASS;
        alpha.arg1.source = Source::Diffuse;
        let program = StageProgram { stages: vec![Stage { texture: None, color: Combine::PASS, alpha }], factor: None };
        let images = Arc::new(StageImages { role, program, textures: Vec::new(), cube: None, vertex_opacity, glow_mask: false });
        Layers::default().with_stages(Staged { images, outer_uv: Vec::new(), inherited: StageCoords::Inherited, tint: [1.0; 4] })
    };
    let mut switch = Layers::default();
    switch.params.mark_switchable();
    let fades = [0.0, 0.2, 1.0];
    for (layers, alphas) in [
        (staged(StageRole::Diffuse, true), fades),
        (staged(StageRole::Diffuse, false), fades),
        (switch, fades),
        (staged(StageRole::Specular, false), [1.0; 3]),
        (Layers::default(), [1.0; 3]),
    ] {
        let mut world = light_world(vec![[0.25; 3]; 3]);
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, shape.positions.clone());
        let target = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let [base, part] = [1, 2].map(ObjectId::from_index);
        let layer = RenderLayers::layer(FIRST_OVERLAY_LAYER);
        let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow: 10 };
        let lit = ActorLit::static_mesh(part, Arc::clone(&shape), [1.0; 3].into(), Vector::ZERO).with_layers(layers.clone()).with_look(ActorLook::Canvas);
        let frame = ActorFrame { place: Some(place), base: Some(LightBase::Canvas((base, 0))) };
        let child = world.spawn((lit, frame, Mesh3d(target.clone()), CanvasDrawn(1), layer.clone())).id();
        let colors = |world: &bevy::ecs::world::World| {
            let mesh = world.resource::<Assets<Mesh>>().get(&target).unwrap();
            let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!() };
            colors.clone()
        };

        world.run_system_once(light_actors::<With<CanvasDrawn>>).unwrap();
        assert!(matches!(world.get::<ActorLit>(child).unwrap().shading, Shading::Vertices { .. }));
        assert_eq!(colors(&world).iter().map(|c| c[3]).collect::<Vec<_>>(), alphas);
        assert!(colors(&world).iter().all(|c| c[..3] != [1.0; 3]));

        let body = ActorLit::new(base, 4, 1.0, Shading::Tint);
        world.spawn((body, ActorFrame { place: Some(place), base: None }, Mesh3d::default(), CanvasDrawn(0), layer));
        world.run_system_once(light_actors::<With<CanvasDrawn>>).unwrap();
        assert!(matches!(world.get::<ActorLit>(child).unwrap().shading, Shading::Tint));
        assert_eq!(colors(&world), alphas.map(|alpha| [1.0, 1.0, 1.0, alpha]));
        let drawn = world.get::<MeshMaterial3d<ActorLitMaterial>>(child).unwrap();
        let extension = &world.resource::<Assets<ActorLitMaterial>>().get(&drawn.0).unwrap().extension;
        assert!(extension.overlay);
        assert_eq!(extension.layers.stage_role(), layers.params.stage_role());
        assert_eq!(extension.layers.switchable(), layers.params.switchable());
    }
}

#[test]
fn repeated_draws_separate_vertex_light_while_sections_share_it() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = light_world(vec![[0.25; 3]; 3]);
    let source = Arc::new(StaticMesh { positions: vec![[0.0; 3]; 3], normals: vec![[0.0, 0.0, 1.0]; 3], ..Default::default() });
    let targets = [(0, 0), (1, 255), (0, 0), (1, 255)].map(|(call, glow)| {
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, source.positions.clone());
        let target = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let lit = ActorLit::static_mesh(ObjectId::from_index(1), Arc::clone(&source), [1.0; 3].into(), Vector::ZERO);
        let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow };
        world.spawn((lit, ActorFrame { place: Some(place), base: None }, Mesh3d(target.clone()), CanvasDrawn(call)));
        target
    });
    world.run_system_once(light_actors::<()>).unwrap();
    let meshes = world.resource::<Assets<Mesh>>();
    assert_eq!(targets.map(|target| meshes.get(&target).unwrap().contains_attribute(ATTRIBUTE_ZONE_TINT)), [false, true, false, true]);
}

#[test]
fn mirrored_sections_relight_after_pivot_and_scale_changes_in_both_modes() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_host::settings::MODERN_GRAPHICS;

    for modern in ["False", "True"] {
        let mut world = light_world(vec![[0.5; 3]; 3]);
        world.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { modern.to_owned() } else { String::new() }));
        let source = Arc::new(StaticMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            ..Default::default()
        });
        let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: [0; 3].into(), glow: 0 };
        let sections = [0, 1].map(|_| {
            let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::all());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, source.positions.clone());
            let target = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let lit = ActorLit::static_mesh(ObjectId::from_index(1), Arc::clone(&source), [1.0; 3].into(), Vector::ZERO);
            let entity = world.spawn((lit, ActorFrame { place: Some(place), base: None }, Mesh3d(target.clone()))).id();
            (entity, target)
        });
        world.run_system_once(light_actors::<()>).unwrap();
        for scale in [[-2.0, 1.0, 0.5], [0.0, 1.0, 1.0], [1.0; 3]] {
            for (entity, target) in &sections {
                let mut query = world.query::<(&mut ActorLit, &mut ActorLightCache)>();
                let (mut lit, mut cache) = query.get_mut(&mut world, *entity).unwrap();
                assert!(cache.lit.is_some());
                lit.resize_static_mesh(&mut cache, scale.into(), [1.0, 2.0, 0.0].into());
                assert!(cache.lit.is_none());
                world.resource_mut::<Assets<Mesh>>().get_mut(target).unwrap().remove_attribute(Mesh::ATTRIBUTE_COLOR);
            }
            world.run_system_once(light_actors::<()>).unwrap();
            for (_, target) in &sections {
                let mesh = world.resource::<Assets<Mesh>>().get(target).unwrap();
                let colors = mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap();
                assert_eq!(colors.len(), 3, "modern={modern} scale={scale:?}");
            }
        }
    }
}

#[test]
fn one_actor_with_different_lod_meshes_gets_colors_for_each_source() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_host::settings::MODERN_GRAPHICS;

    for modern in ["False", "True"] {
        let mut world = light_world(vec![[0.5; 3]; 3]);
        world.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { modern.to_owned() } else { String::new() }));
        let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: [0; 3].into(), glow: 0 };
        let actor = ObjectId::from_index(1);
        let mut targets = Vec::new();
        for count in [713, 3380, 361] {
            let source = StaticMesh { positions: vec![[0.0; 3]; count], normals: vec![[0.0, 0.0, 1.0]; count], ..Default::default() };
            let lit = ActorLit::static_mesh(actor, Arc::new(source), [1.0; 3].into(), Vector::ZERO);
            let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::all());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; count]);
            let target = world.resource_mut::<Assets<Mesh>>().add(mesh);
            world.spawn((lit, ActorFrame { place: Some(place), base: None }, Mesh3d(target.clone())));
            targets.push((target, count));
        }
        world.run_system_once(light_actors::<()>).expect("relight the actor's sections");
        for (target, count) in targets {
            let mesh = world.resource::<Assets<Mesh>>().get(&target).expect("section");
            assert_eq!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).expect("vertex lighting").len(), count, "modern={modern}");
        }
    }
}

fn panel() -> ActorLit {
    let mesh = StaticMesh { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], normals: vec![[0.0, 0.0, 1.0]; 3], ..Default::default() };
    ActorLit::static_mesh(ObjectId::from_index(1), Arc::new(mesh), [1.0; 3].into(), Vector::ZERO)
}

fn saved_light(colors: &[[u8; 4]]) -> Arc<StaticMeshInstance> {
    Arc::new(StaticMeshInstance { colors: colors.to_vec(), lights: Vec::new() })
}

fn world_with_light(light: MeshLight) -> bevy::ecs::world::World {
    let mut world = light_world(vec![[0.5; 3]; 3]);
    let light = MeshLight { location: [0.0, 0.0, 60.0].into(), brightness: 255.0, ..light };
    Arc::get_mut(world.resource_mut::<ShownScene>().lighting.as_mut().unwrap()).unwrap().lights.insert(1, light);
    Arc::get_mut(world.resource_mut::<LevelCollision>().0.as_mut().unwrap()).unwrap().model.lights = vec![1, 0];
    world
}

fn vertex_values(mesh: &Mesh, attribute: MeshVertexAttribute) -> &[[f32; 4]] {
    let Some(bevy::mesh::VertexAttributeValues::Float32x4(values)) = mesh.attribute(attribute) else { panic!("{} is missing", attribute.name) };
    values
}

fn relight_through_resizes(world: &mut bevy::ecs::world::World, lit: ActorLit, glow: u8, check: impl Fn(&Mesh)) {
    use bevy::ecs::system::RunSystemOnce;

    let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::all());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
    let target = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let place = ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow };
    let entity = world.spawn((lit, ActorFrame { place: Some(place), base: None }, Mesh3d(target.clone()))).id();
    for scale in [None, Some([-2.0, 1.0, 0.5]), Some([1.0; 3])] {
        if let Some(scale) = scale {
            let mut query = world.query::<(&mut ActorLit, &mut ActorLightCache)>();
            let (mut lit, mut cache) = query.get_mut(world, entity).unwrap();
            lit.resize_static_mesh(&mut cache, scale.into(), [1.0, 2.0, 0.0].into());
            world.resource_mut::<Assets<Mesh>>().get_mut(&target).unwrap().remove_attribute(Mesh::ATTRIBUTE_COLOR);
        }
        world.run_system_once(light_actors::<()>).unwrap();
        check(world.resource::<Assets<Mesh>>().get(&target).unwrap());
    }
    world.despawn(entity);
}

const ROOM_AMBIENT: u8 = 63;

#[test]
fn a_placed_mesh_keeps_its_saved_light_through_resizes_and_glow() {
    use p2_host::settings::MODERN_GRAPHICS;

    let saved = [[10, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255]];
    for modern in ["False", "True"] {
        let mut world = world_with_light(MeshLight::default());
        world.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { modern.to_owned() } else { String::new() }));
        let lit = panel().with_mesh_lighting(LightPick::PLAIN, Some(saved_light(&saved)));
        let steady = lighting_colors(&saved.map(|color| color.map(|c| c.saturating_add(ROOM_AMBIENT))));
        relight_through_resizes(&mut world, lit.clone(), 0, |mesh| {
            assert_eq!(vertex_values(mesh, Mesh::ATTRIBUTE_COLOR), steady, "modern={modern}");
        });
        let glowing = saved.map(|[r, g, b, _]| [f32::from(r), f32::from(g), f32::from(b), 1.0]);
        relight_through_resizes(&mut world, lit, 255, |mesh| {
            assert_eq!(vertex_values(mesh, Mesh::ATTRIBUTE_COLOR), glowing, "modern={modern}");
            assert!(vertex_values(mesh, ATTRIBUTE_ZONE_TINT).iter().all(|tint| tint[..3] == [0.5; 3]));
        });
    }
}

#[test]
fn a_placed_mesh_without_fitting_light_takes_only_the_lights_of_its_pick() {
    let plain = MeshLight::default();
    let [special, dynamic, changed] = [MeshLight { special_lit: true, ..plain }, MeshLight { dynamic: true, ..plain }, MeshLight { changed: true, ..plain }];
    let pick = |special_lit, baked| LightPick { special_lit, baked };
    for (pick, light, taken) in [
        (pick(false, false), plain, true),
        (pick(false, false), special, false),
        (pick(true, false), special, true),
        (pick(true, false), plain, false),
        (pick(false, true), plain, false),
        (pick(false, true), dynamic, true),
        (pick(false, true), changed, true),
        (pick(true, true), dynamic, false),
    ] {
        let mut world = world_with_light(light);
        for instance in [None, Some(saved_light(&[[200; 4]; 2]))] {
            let lit = panel().with_mesh_lighting(pick, instance);
            for (glow, dark) in [(0, lighting_colors(&[[ROOM_AMBIENT; 4]])[0][0]), (255, 0.0)] {
                relight_through_resizes(&mut world, lit.clone(), glow, |mesh| {
                    let colors = vertex_values(mesh, Mesh::ATTRIBUTE_COLOR);
                    assert_eq!(colors.len(), 3);
                    assert!(colors.iter().all(|color| if taken { color[0] > dark } else { color[0] == dark }), "{pick:?} {light:?} glow={glow}: {colors:?}");
                });
            }
        }
    }
}

#[derive(Resource)]
struct SpawnSections(ActorLook);

const DRAWN_ACTOR: ObjectId = ObjectId::from_index(1);
const DRAWN_SKIN: [u8; 4] = [0, 0, 255, 255];

fn frame_at(z: f32) -> ActorFrame {
    ActorFrame { place: Some(ActorPlace { location: [0.0, 0.0, z].into(), rotation: Rotator::ZERO, glow: 0 }), base: None }
}

fn spawn_sections(mut commands: Commands, wanted: Res<SpawnSections>, mut materials: crate::world::view::ActorMaterials) {
    use p2_assets::RenderState;
    use crate::world::scene::MaterialImages;
    use crate::world::shader_layers::SkinColor;
    use crate::world::view::{FollowActor, OverlaySlot, spawn_actor_sections};

    commands.remove_resource::<SpawnSections>();
    let state = RenderState { color: Some([128, 200, 255, 255]), color_blend: true, ..Default::default() };
    let mut painted = SectionView::textured(Handle::default(), Some(MaterialImages { state, skin: Some(SkinColor::default()), ..Default::default() }));
    painted.bind_skin_color(DRAWN_ACTOR, Some(0));
    materials.set_skin_colors(DRAWN_ACTOR, Some(0), vec![DRAWN_SKIN]);
    let root = commands.spawn((Transform::default(), Visibility::default())).id();
    let follow = FollowActor { actor: DRAWN_ACTOR, scale: [1.0; 3].into(), pre_pivot: Vector::ZERO, skeletal: None };
    let lit = ActorLit::new(DRAWN_ACTOR, 4, 10.0, Shading::Tint);
    let canvas = (OverlaySlot(Some(0)), CanvasDrawn(0), frame_at(50.0));
    for lit in [Some(lit.clone()), None] {
        spawn_actor_sections(&mut commands, root, vec![painted.clone()], Transform::default(), (DRAWN_ACTOR, follow), (&mut materials, wanted.0), lit, canvas);
    }
    let plain = SectionView::textured(Handle::default(), None);
    spawn_actor_sections(&mut commands, root, vec![plain], Transform::default(), (DRAWN_ACTOR, follow), (&mut materials, ActorLook::Spawned), Some(lit), frame_at(50.0));
}

fn canvas_app(mode: &str) -> App {
    use bevy::app::PostUpdate;
    use bevy::ecs::prelude::resource_exists;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::image::Image;
    use bevy::time::TimeUpdateStrategy;
    use p2_host::settings::MODERN_GRAPHICS;
    use crate::lighting::lamps::{ScreenTexture, follow_atlas};
    use crate::modern::{ModernFlags, add_modern_flags};
    use crate::world::view::{SceneViewSystems, tests::view_app};

    let mut app = view_app();
    let mut level = light_world(vec![[0.5; 3], [0.1; 3], [0.9; 3]]);
    app.insert_resource(level.remove_resource::<ShownScene>().unwrap());
    app.insert_resource(level.remove_resource::<LevelCollision>().unwrap());
    let settings = Settings::read(|query| if query == MODERN_GRAPHICS { mode.to_owned() } else { String::new() });
    let modern = settings.modern_graphics();
    app.insert_resource(settings);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(125)));
    add_modern_flags(&mut app);
    app.world_mut().resource_mut::<ModernFlags>().key.mirror = modern;
    let screen = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    app.init_resource::<ScreenTexture>();
    app.world_mut().resource_mut::<ScreenTexture>().image = Some(screen);
    follow_atlas::<ScreenTexture>(&mut app);
    app.add_systems(PostUpdate, spawn_sections.run_if(resource_exists::<SpawnSections>).before(SceneViewSystems::Overlays));
    app.update();
    app
}

fn draw_sections(app: &mut App, look: ActorLook) -> [Entity; 2] {
    use bevy::ecs::prelude::Without;
    app.insert_resource(SpawnSections(look));
    app.update();
    let world = app.world_mut();
    let canvas = world.query_filtered::<Entity, (With<CanvasDrawn>, With<ActorLit>)>().single(world).unwrap();
    let placed = world.query_filtered::<Entity, (With<ActorLit>, Without<CanvasDrawn>)>().single(world).unwrap();
    [canvas, placed]
}

fn root_of(app: &App, section: Entity) -> Entity {
    app.world().get::<ChildOf>(section).unwrap().parent()
}

fn bound_material(app: &App, section: Entity) -> AssetId<ActorLitMaterial> {
    use crate::lighting::lamps::ScreenTexture;
    use crate::modern::{MODERN_FLAGS, ModernFlags};
    let world = app.world();
    let id = world.get::<MeshMaterial3d<ActorLitMaterial>>(section).expect("a lit section").0.id();
    let lit = world.resource::<Assets<ActorLitMaterial>>().get(id).unwrap();
    let screen = &world.resource::<ScreenTexture>().image;
    assert!(screen.is_some());
    assert_eq!(&lit.base.normal_map_texture, screen);
    assert_eq!((&lit.extension.modern_flags, &lit.extension.actor_lights), (&MODERN_FLAGS, &records::ACTOR_LIGHTS));
    assert_eq!(lit.extension.modern.mirror, world.resource::<ModernFlags>().key.mirror);
    id
}

#[test]
fn a_canvas_section_is_lit_on_its_spawn_frame_and_fades_once_a_frame() {
    for mode in ["False", "True"] {
        check_spawn_frame(mode);
    }
}

fn check_spawn_frame(mode: &str) {
    use bevy::color::Color;
    use bevy::ecs::prelude::Without;
    use crate::world::scene::linear_tint;

    let mut app = canvas_app(mode);
    let [canvas, placed] = draw_sections(&mut app, ActorLook::Canvas);
    let material = bound_material(&app, canvas);
    let modern = app.world().resource::<Settings>().modern_graphics();
    let world = app.world_mut();
    let unlit = world.query_filtered::<Entity, (With<CanvasDrawn>, Without<ActorLit>)>().single(world).unwrap();
    let lit = world.resource::<Assets<ActorLitMaterial>>().get(material).unwrap();
    let [r, g, b, a] = linear_tint(Some(DRAWN_SKIN));
    assert_eq!(lit.base.base_color, Color::linear_rgba(r, g, b, a));
    assert_eq!(world.get::<ActorLightCache>(canvas).unwrap().view_model, modern);
    assert!(lit.extension.overlay);
    assert!(world.get::<MeshMaterial3d<BlendedMaterial>>(canvas).is_none());
    assert!(world.get::<ActorLightRecord>(canvas).is_some());
    assert_ne!(world.get::<MeshTag>(canvas).expect("a record slot").value >> records::SLOT_TAG_SHIFT, 0);
    assert!(world.get::<MeshMaterial3d<BlendedMaterial>>(unlit).is_some(), "an unlit section keeps its material");
    assert!(world.get::<MeshMaterial3d<ActorLitMaterial>>(unlit).is_none() && world.get::<ActorLightRecord>(unlit).is_none());
    assert!(world.get::<MeshMaterial3d<ActorLitMaterial>>(placed).is_none(), "world actors stay in Update");
    if modern {
        assert!(world.get::<ActorLightFade>(canvas).unwrap().reach.is_some());
        return;
    }

    app.update();
    let target = |app: &App, entity| app.world().get::<ActorLightFade>(entity).unwrap().target.expect("lit").ambient;
    let before = [canvas, placed].map(|entity| (entity, target(&app, entity)));
    for (entity, _) in before {
        app.world_mut().entity_mut(entity).insert(frame_at(-50.0));
    }
    app.update();
    let step = settle_step(app.world().resource::<Time>().delta_secs(), LIGHT_SETTLE_SECONDS);
    for (entity, old) in before {
        let new = target(&app, entity);
        assert_ne!(old, new);
        assert_eq!(app.world().get::<ActorLightFade>(entity).unwrap().shown.unwrap().ambient, old.lerp(new, step));
    }
}

#[test]
fn respawned_canvas_sections_free_their_old_material_and_are_bound_at_once() {
    for mode in ["False", "True"] {
        let mut app = canvas_app(mode);
        let mut drawn = Vec::new();
        let mut shared = None;
        for _ in 0..4 {
            let [canvas, placed] = draw_sections(&mut app, ActorLook::Canvas);
            let material = bound_material(&app, canvas);
            assert!(!drawn.contains(&material));
            drawn.push(material);
            app.update();
            app.update();
            let held = bound_material(&app, placed);
            assert_eq!(*shared.get_or_insert(held), held);
            assert_eq!(app.world().resource::<Assets<ActorLitMaterial>>().len(), 2);
            let root = root_of(&app, canvas);
            app.world_mut().entity_mut(root).despawn();
        }
        app.update();
        let left: Vec<_> = app.world().resource::<Assets<ActorLitMaterial>>().ids().collect();
        assert_eq!(left, Vec::from_iter(shared));
    }
}

#[test]
fn a_canvas_section_with_a_shared_starting_material_keeps_its_look_after_a_respawn() {
    let mut app = canvas_app("False");
    let [first, second] = [(); 2].map(|()| {
        let [canvas, _] = draw_sections(&mut app, ActorLook::Spawned);
        let material = bound_material(&app, canvas);
        let root = root_of(&app, canvas);
        app.world_mut().entity_mut(root).despawn();
        app.update();
        material
    });
    assert_eq!(first, second);
}

#[test]
fn a_canvas_section_keeps_its_material_while_hidden() {
    let mut app = canvas_app("False");
    let [canvas, _] = draw_sections(&mut app, ActorLook::Canvas);
    let drawn = bound_material(&app, canvas);
    let root = root_of(&app, canvas);
    for shown in [Visibility::Hidden, Visibility::Inherited] {
        app.world_mut().entity_mut(root).insert(shown);
        app.update();
        app.update();
        assert_eq!(bound_material(&app, canvas), drawn);
    }
}
