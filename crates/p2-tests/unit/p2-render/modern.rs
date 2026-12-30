use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

use super::*;
use crate::world::view::{FIRST_OVERLAY_LAYER, SKY_LAYER};
use p2_render_cpu::LightEffect;
use p2_host::settings::{MODERN_GRAPHICS, MODERN_REFLECTION_STRENGTH, MODERN_REFLECTIONS, MODERN_SHADOW_QUALITY};
use crate::lighting::actor_light::LightEnvironment;

#[test]
fn the_image_page_updates_the_world_aa_and_releases_it_in_retail() {
    use p2_host::settings::{MODERN_AA_QUALITY, MODERN_ANTI_ALIASING};

    let mut world = World::new();
    let scene = world.spawn((Camera3d::default(), SceneView::default())).id();
    let hud = world.spawn(crate::world::view::hud_camera()).id();
    for (master, aa, quality) in [("True", "2", ""), ("True", "2", "3"), ("True", "1", "0"), ("False", "2", "3")] {
        world.insert_resource(Settings::read(|key| match key {
            MODERN_GRAPHICS => master,
            MODERN_ANTI_ALIASING => aa,
            MODERN_AA_QUALITY => quality,
            _ => "",
        }.to_owned()));
        world.run_system_once(apply).unwrap();
        let smaa = world.get::<Smaa>(scene);
        let fxaa = world.get::<Fxaa>(scene);
        if master == "False" {
            assert!(smaa.is_none() && fxaa.is_none() && world.get::<Hdr>(scene).is_none());
        } else if aa == "2" {
            assert!(fxaa.is_none());
            assert!(smaa.unwrap().preset == if quality.is_empty() { SmaaPreset::High } else { SmaaPreset::Ultra });
        } else {
            assert!(smaa.is_none() && matches!(fxaa.unwrap().edge_threshold, Sensitivity::Low));
        }
        assert!(world.get::<Smaa>(hud).is_none() && world.get::<Fxaa>(hud).is_none());
    }
}

#[test]
fn the_reflection_pass_turns_the_mirror_on() {
    let settings = |level: &str, strength: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_REFLECTIONS => level.to_owned(),
            MODERN_REFLECTION_STRENGTH => strength.to_owned(),
            _ => String::new(),
        })
    };
    assert_eq!([("2", "10"), ("0", "10"), ("2", "0")].map(|(level, strength)| mirror_on(|row| settings(level, strength).modern_level(row))), [true, false, false]);
}

#[test]
fn the_modern_flag_holds_each_effect() {
    let settings = |master: &str, relief: &str, specular: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => master.to_owned(),
            MODERN_RELIEF => relief.to_owned(),
            MODERN_SPECULAR => specular.to_owned(),
            _ => String::new(),
        })
    };
    assert_eq!(modern_flag(&settings("False", "False", "False")), 0);
    assert_eq!(modern_flag(&settings("True", "", "")), MODERN_ON);
    assert_eq!(modern_flag(&settings("True", "False", "True")), MODERN_ON | NO_RELIEF);
    assert_eq!(modern_flag(&settings("True", "True", "False")), MODERN_ON | NO_GLOSS);
    assert_eq!(modern_flag(&settings("True", "False", "False")), MODERN_ON | NO_RELIEF | NO_GLOSS);
}

#[test]
fn view_effects_scale_with_their_levels() {
    let total = |level| bloom(level).intensity + bloom(level).low_frequency_boost;
    assert!((total(10) - 0.9).abs() < 1e-6 && (total(5) - 0.45).abs() < 1e-6);
    assert!(bloom(10).threshold <= 0.35 && bloom(10).threshold_softness >= 1.0, "every pixel feeds the haze");
}

#[test]
fn the_sun_carries_the_overlap_the_shaders_tell_it_by() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/sun_shadow.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(shader, "SUN_OVERLAP") as f32, SUN_OVERLAP);
}

#[test]
fn ambient_fades_then_lands_on_the_zone() {
    let (dark, bright) = (LinearRgba::rgb(0.0, 0.0, 0.0), LinearRgba::rgb(1.0, 0.5, 0.25));
    assert_eq!(blend_light(dark, bright, 0.5), LinearRgba::rgb(0.5, 0.25, 0.125));
    assert_eq!(blend_light(dark, bright, 0.0), dark);
    assert_eq!(blend_light(dark, bright, 1.0), bright);
    let mut shown = dark;
    for _ in 0..32 {
        shown = blend_light(shown, bright, 0.25);
    }
    assert_eq!(shown, bright);
}

fn light(effect: LightEffect, brightness: f32, x: f32) -> MeshLight {
    MeshLight { light_type: p2_render_cpu::LightType::Steady, effect, brightness, location: Vector::from([x, 0.0, 0.0]), ..MeshLight::default() }
}

#[test]
fn casters_carry_the_caster_layers_only_in_the_world() {
    let world = RenderLayers::layer(0);
    let still = RenderLayers::from_layers(&[0, CASTER_LAYER, STATIC_CASTER_LAYER]);
    let moving = RenderLayers::from_layers(&[0, CASTER_LAYER, MOVER_LAYER]);
    assert!(caster_layers(&world, true, false) == still);
    assert!(caster_layers(&world, true, true) == moving);
    assert!(caster_layers(&moving, true, false) == still);
    assert!(caster_layers(&still, false, false) == world);
    let overlay = RenderLayers::none().with(FIRST_OVERLAY_LAYER + 77);
    assert!(caster_layers(&overlay, true, true) == overlay);
    assert!(caster_layers(&RenderLayers::from_layers(&[MIRRORED_LAYER, CASTER_LAYER, MOVER_LAYER]), true, true) == RenderLayers::layer(MIRRORED_LAYER));
    let sky = RenderLayers::layer(SKY_LAYER);
    assert!(caster_layers(&sky, true, false) == sky);
    let view = RenderLayers::from_layers(&[0, SUN_VIEW_LAYER]);
    assert!(!view.intersects(&RenderLayers::from_layers(&[CASTER_LAYER, MOVER_LAYER, STATIC_CASTER_LAYER])));
    assert!(!overlay.intersects(&RenderLayers::from_layers(&[SUN_VIEW_LAYER, CASTER_LAYER, MOVER_LAYER, STATIC_CASTER_LAYER])));
    assert_eq!(caster_layers(&overlay.clone().with(CASTER_LAYER), true, false), overlay);
}

#[test]
fn no_caster_lands_on_the_sun_view_layer() {
    let sun_view = RenderLayers::layer(SUN_VIEW_LAYER);
    for layers in [RenderLayers::layer(0), RenderLayers::layer(FIRST_OVERLAY_LAYER), RenderLayers::from_layers(&[0, CASTER_LAYER, MOVER_LAYER])] {
        for (casts, mover) in [(false, false), (true, false), (true, true)] {
            assert!(!caster_layers(&layers, casts, mover).intersects(&sun_view));
        }
    }
}

#[test]
fn overlays_see_the_sun_only_under_modern() {
    let settings = |on: &'static str| Settings::read(move |query| if query == MODERN_GRAPHICS { on.to_owned() } else { String::new() });
    let mut world = World::new();
    world.spawn(SceneView::default());
    let own = RenderLayers::layer(FIRST_OVERLAY_LAYER);
    let overlay = world.spawn((OverlayCamera::Slot(0), own.clone())).id();
    world.spawn(DirectionalLight::default());
    let layers = |world: &World| world.get::<RenderLayers>(overlay).cloned();
    world.insert_resource(settings("True"));
    world.run_system_once(overlay_light).expect("runs");
    assert_eq!(layers(&world), Some(own.clone().with(SUN_VIEW_LAYER)));
    world.insert_resource(settings("False"));
    world.run_system_once(overlay_light).expect("runs");
    assert_eq!(layers(&world), Some(own));
}

#[test]
fn weapon_and_mirror_cameras_take_the_eyes_ambient_and_hdr() {
    let mut world = World::new();
    let ambient = AmbientLight { color: Color::LinearRgba(LinearRgba::new(0.1, 0.2, 0.3, 4.0)), brightness: 1.0, affects_lightmapped_meshes: false };
    let eye = world.spawn((SceneView::default(), ambient.clone(), Hdr, Msaa::Off)).id();
    let overlay = world.spawn((OverlayCamera::Slot(0), AmbientLight::default(), Msaa::Sample4)).id();
    let mirror = world.spawn((ChildCamera(bevy::asset::Handle::default()), AmbientLight::default(), Msaa::Sample4)).id();
    world.run_system_once(follow_view_light).expect("runs");
    for camera in [overlay, mirror] {
        assert!(world.get::<AmbientLight>(camera).is_some_and(|light| light.color == ambient.color && light.brightness == ambient.brightness));
        assert!(world.get::<Hdr>(camera).is_some());
        assert_eq!(world.get::<Msaa>(camera), Some(&Msaa::Off));
    }
    world.entity_mut(eye).remove::<Hdr>().insert(Msaa::Sample4);
    let late = world.spawn((ChildCamera(bevy::asset::Handle::default()), AmbientLight::default(), Msaa::Off)).id();
    world.run_system_once(follow_view_light).expect("retail");
    for camera in [overlay, mirror, late] {
        assert!(world.get::<Hdr>(camera).is_none());
        assert_eq!(world.get::<Msaa>(camera), Some(&Msaa::Sample4));
    }
}

#[test]
fn see_through_surfaces_do_not_cast() {
    for mode in [AlphaMode::Blend, AlphaMode::Premultiplied, AlphaMode::Add, AlphaMode::Multiply, AlphaMode::Mask(2.0)] {
        assert!(see_through_mode(mode));
    }
    for mode in [AlphaMode::Opaque, AlphaMode::Mask(0.5)] {
        assert!(!see_through_mode(mode));
    }
}

#[test]
fn every_solid_world_mesh_casts_and_movers_stand_apart() {
    let settings = |on: &'static str| Settings::read(move |query| if query == MODERN_GRAPHICS { on.to_owned() } else { String::new() });
    let mut world = World::new();
    world.insert_resource(settings("True"));
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let floor = world.spawn(Mesh3d::default()).id();
    let prop = world.spawn((Mesh3d::default(), follow)).id();
    let settled = world.spawn((Mesh3d::default(), follow, StillProp(true))).id();
    let backdrop = world.spawn((Mesh3d::default(), NoSunCast)).id();
    let unshadowed = world.spawn((Mesh3d::default(), follow, NoSunCast)).id();
    let weapon = world.spawn((Mesh3d::default(), follow, RenderLayers::layer(FIRST_OVERLAY_LAYER))).id();
    let hud = world.spawn((Mesh3d::default(), follow, CanvasDrawn(0))).id();
    let system = world.register_system(sun_casters);
    world.run_system(system).unwrap();
    let on = |world: &World, entity: Entity, layer: usize| world.get::<RenderLayers>(entity).is_some_and(|layers| layers.intersects(&RenderLayers::layer(layer)));
    assert!(on(&world, floor, CASTER_LAYER) && on(&world, floor, STATIC_CASTER_LAYER) && !on(&world, floor, MOVER_LAYER));
    assert!(on(&world, prop, CASTER_LAYER) && on(&world, prop, MOVER_LAYER) && !on(&world, prop, STATIC_CASTER_LAYER));
    assert!(on(&world, settled, STATIC_CASTER_LAYER) && !on(&world, settled, MOVER_LAYER));
    assert!(!on(&world, backdrop, CASTER_LAYER) && !on(&world, weapon, CASTER_LAYER) && !on(&world, hud, CASTER_LAYER));
    for still in [false, true] {
        world.entity_mut(unshadowed).insert(StillProp(still));
        world.run_system(system).unwrap();
        for layer in [CASTER_LAYER, STATIC_CASTER_LAYER, MOVER_LAYER, RESTING_PROP_LAYER] {
            assert!(!on(&world, unshadowed, layer));
        }
    }
    world.insert_resource(settings("False"));
    world.run_system(system).unwrap();
    assert!(!on(&world, prop, CASTER_LAYER) && !on(&world, floor, CASTER_LAYER));
}

#[test]
fn switched_sections_refresh_sun_layers_without_replacing_handles() {
    use crate::world::scene::SectionView;
    use crate::world::view::{SwitchedLook, restyle_switched};
    let mut world = World::new();
    let settings = |on: &'static str| Settings::read(move |key| if key == MODERN_GRAPHICS { on.into() } else { String::new() });
    let image = bevy::asset::Handle::default();
    let base = StandardMaterial { base_color_texture: Some(image.clone()), ..Default::default() };
    let mut plain = Assets::<StandardMaterial>::default();
    let fixed = world.spawn((Mesh3d::default(), MeshMaterial3d(plain.add(base.clone())))).id();
    world.insert_resource(plain);
    let mut decals = Assets::<BlendedMaterial>::default();
    let material = decals.add(BlendedMaterial { base, extension: OpaqueDecals::new(&Default::default()) });
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let moving = world.spawn((Mesh3d::default(), follow, MeshMaterial3d(material))).id();
    world.insert_resource(decals);
    let system = world.register_system(sun_casters);
    let section = |alpha_mode| SectionView { alpha_mode, ..SectionView::textured(Default::default(), None) };
    let mut previous = AlphaMode::Opaque;
    for mode in ["False", "True", "False"] {
        world.insert_resource(settings(mode));
        for alpha in [AlphaMode::Mask(0.5), AlphaMode::Blend, AlphaMode::Opaque] {
            let look = SwitchedLook { was: section(previous), now: section(alpha) };
            restyle_switched(&mut world, &[(image.id(), look)].into());
            let fixed_handle = world.get::<MeshMaterial3d<StandardMaterial>>(fixed).unwrap();
            let moving_handle = world.get::<MeshMaterial3d<BlendedMaterial>>(moving).unwrap();
            assert_eq!(world.resource::<Assets<StandardMaterial>>().get(&fixed_handle.0).unwrap().alpha_mode, alpha);
            assert_eq!(world.resource::<Assets<BlendedMaterial>>().get(&moving_handle.0).unwrap().base.alpha_mode, alpha);
            previous = alpha;
            world.run_system(system).unwrap();
            let casts = mode == "True" && alpha != AlphaMode::Blend;
            for (entity, layer) in [(fixed, STATIC_CASTER_LAYER), (moving, MOVER_LAYER)] {
                let layers = world.get::<RenderLayers>(entity).cloned().unwrap_or_default();
                let expected = if casts { RenderLayers::from_layers(&[0, CASTER_LAYER, layer]) } else { RenderLayers::layer(0) };
                assert_eq!(layers, expected, "{mode} {alpha:?} {entity:?}");
            }
            world.run_system(system).unwrap();
        }
    }
}

#[test]
fn a_mover_casts_while_shadows_are_on() {
    let settings = |quality: &'static str| {
        Settings::read(move |query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_SHADOW_QUALITY => quality.to_owned(),
            _ => String::new(),
        })
    };
    let mut world = World::new();
    world.insert_resource(settings("1"));
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let prop = world.spawn((Mesh3d::default(), follow)).id();
    let system = world.register_system(sun_casters);
    world.run_system(system).unwrap();
    let moves = |world: &World| world.get::<RenderLayers>(prop).is_some_and(|layers| layers.intersects(&RenderLayers::layer(MOVER_LAYER)));
    assert!(moves(&world));
    world.insert_resource(settings("0"));
    world.run_system(system).unwrap();
    assert!(!moves(&world));
}

#[test]
fn suns_on_one_direction_add_up_and_others_are_fills() {
    let down = p2_math::Rotator { pitch: -16384, yaw: 0, roll: 0 };
    let slanted = p2_math::Rotator { pitch: -8192, yaw: 0, roll: 0 };
    let sun = |brightness: f32, rotation, x: f32| MeshLight { rotation, ..light(LightEffect::Sunlight, brightness, x) };
    let lights = [sun(128.0, down, 1.0), sun(64.0, down, 2.0), sun(32.0, down, 3.0), sun(40.0, slanted, 4.0)];
    let environment = LightEnvironment::new(lights.into_iter().enumerate().map(|(key, light)| (key as i32, light)).collect(), Vec::new(), 1.0);
    let alone = linear_light(sun(128.0, down, 1.0).color(1.0));
    let together = linear_light(sun(224.0, down, 1.0).color(1.0));
    let shown = sun_color(environment.sun_set());
    assert!(shown[0] > alone[0] * 2.0, "the stacked suns are not in the sun: {shown:?} against one sun {alone:?}");
    assert!((shown[0] - together[0]).abs() < together[0] * 0.02, "{shown:?} against {together:?}");
    assert_eq!(fill_suns(environment.sun_set()).len(), 1);
}

#[test]
fn a_copy_of_the_suns_in_another_zone_does_not_add_up() {
    let down = p2_math::Rotator { pitch: -16384, yaw: 0, roll: 0 };
    let sun = |brightness: f32, x: f32| MeshLight { rotation: down, ..light(LightEffect::Sunlight, brightness, x) };
    let one_zone = [sun(128.0, 1.0), sun(64.0, 2.0)];
    let copies = [sun(128.0, 1.0), sun(64.0, 2.0), sun(128.0, 101.0), sun(64.0, 102.0), sun(128.0, 201.0), sun(64.0, 202.0)];
    let environment = |lights: &[MeshLight]| LightEnvironment::new(lights.iter().enumerate().map(|(key, light)| (key as i32, *light)).collect(), Vec::new(), 1.0);
    let zone_of = |at: Vector| (at.x / 100.0) as u8;
    let wanted = sun_color(environment(&one_zone).sun_set());
    assert!(sun_color(environment(&copies).sun_set())[0] > wanted[0] * 4.0);
    assert_eq!(sun_color(environment(&copies).suns_of_one_zone(zone_of).sun_set()), wanted);
}

#[test]
fn a_zone_has_the_set_of_its_own_suns_without_the_special_ones() {
    let down = p2_math::Rotator { pitch: -16384, yaw: 0, roll: 0 };
    let sun = |brightness: f32, x: f32| MeshLight { rotation: down, ..light(LightEffect::Sunlight, brightness, x) };
    let lights = [sun(128.0, 1.0), sun(64.0, 101.0), MeshLight { special_lit: true, ..sun(200.0, 102.0) }, MeshLight { special_lit: true, ..sun(90.0, 201.0) }];
    let environment = LightEnvironment::new(lights.into_iter().enumerate().map(|(key, light)| (key as i32, light)).collect(), Vec::new(), 1.0)
        .suns_of_one_zone(|at| (at.x / 100.0) as u8);
    let color = |zone: u8| environment.zone_sun_set(zone).map(sun_color);
    assert_eq!(color(0), Some(linear_light(sun(128.0, 1.0).color(1.0))));
    assert_eq!(color(1), Some(linear_light(sun(64.0, 101.0).color(1.0))));
    assert_eq!(color(2), None);
    assert_eq!(color(3), None);
}

#[test]
fn the_world_camera_skips_its_window_copy_only_while_a_hud_camera_finishes_the_frame() {
    let output_of = |modern: &'static str, hud: Option<HudCamera>| {
        let mut world = World::new();
        world.insert_resource(Settings::read(move |query| if query == MODERN_GRAPHICS { modern.to_owned() } else { String::new() }));
        let scene = world.spawn((Camera3d::default(), SceneView::default())).id();
        if let Some(hud) = hud {
            world.spawn((Camera3d::default(), hud));
        }
        world.run_system_once(apply).expect("runs");
        let mode = world.get::<Camera>(scene).expect("spawned").output_mode;
        (matches!(mode, CameraOutputMode::Skip), matches!(mode, CameraOutputMode::Write { blend_state: Some(_), .. }))
    };
    for modern in ["False", "True"] {
        assert_eq!(output_of(modern, Some(HudCamera)), (true, false), "{modern}");
    }
    assert_eq!(output_of("True", None), (false, true));
    assert_eq!(output_of("False", None), (false, false));
}

#[test]
fn the_shaders_use_the_display_curve_of_the_cpu() {
    let color = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/color.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(color, "DISPLAY_GAMMA") as f32, p2_math::DISPLAY_GAMMA);
}
