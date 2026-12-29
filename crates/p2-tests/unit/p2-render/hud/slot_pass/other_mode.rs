use bevy::app::App;
use bevy::asset::{AssetApp, AssetId, AssetPlugin, Assets, Handle};
use bevy::camera::Camera3d;
use bevy::core_pipeline::prepass::NormalPrepass;
use bevy::ecs::system::RunSystemOnce;
use bevy::mesh::Mesh;
use bevy::pbr::Material;
use bevy::render::RenderStartup;
use bevy::render::render_asset::RenderAssets;
use p2_assets::FrameBufferBlending;
use p2_host::settings::{MODERN_AO, MODERN_CONTACT_SHADOWS, MODERN_GRAPHICS, MODERN_INDIRECT, MODERN_REFLECTION_STRENGTH, MODERN_REFLECTIONS, MSAA};

use super::super::tests::{drawn_key, opaque, skinned_world, slot_pass_app, weapon_look, weapon_section};
use super::*;
use crate::lighting::lamps::{ScreenTexture, follow_atlas};
use crate::modern::{ModernFlags, ModernKey, add_modern_flags, apply};
use crate::post::debug_view::DebugView;
use crate::world::components::SceneView;
use crate::world::mesh_light::MeshLitMaterial;
use crate::world::scene::SectionView;
use crate::world::shader_layers::PassState;
use crate::world::view::SceneLights;

const NO_NORMALS: [(&str, &str); 4] = [(MODERN_REFLECTIONS, "0"), (MODERN_AO, "0"), (MODERN_CONTACT_SHADOWS, "0"), (MODERN_INDIRECT, "0")];

fn settings(master: &str, options: &[(&str, &str)]) -> Settings {
    Settings::read(|query| {
        let set = options.iter().find(|&&(key, _)| key == query).map_or("", |&(_, value)| value);
        let text = if query == MODERN_GRAPHICS { master } else { set };
        text.to_owned()
    })
}

fn looks(options: &[(&str, &str)]) -> ModeLooks {
    ModeLooks::extract_resource(&settings("False", options))
}

#[test]
fn both_looks_follow_the_options_whichever_mode_is_on() {
    let mut cases = vec![
        (vec![], 1, true, true),
        (vec![(MSAA, "4")], 4, true, true),
        (vec![(MSAA, "3")], 1, true, true),
        (vec![(MODERN_REFLECTIONS, "0")], 1, false, true),
        (vec![(MODERN_REFLECTION_STRENGTH, "0")], 1, false, true),
        (NO_NORMALS.to_vec(), 1, false, false),
    ];
    for (index, mirror) in [true, false, false, false].into_iter().enumerate() {
        let mut one = NO_NORMALS.to_vec();
        one[index].1 = "1";
        cases.push((one, 1, mirror, true));
    }
    for (options, samples, mirror, screen_bound) in cases {
        let [classic, modern] = ["False", "True"].map(|master| settings(master, &options));
        let looks = ModeLooks::extract_resource(&classic);
        assert_eq!(looks, ModeLooks::extract_resource(&modern), "{options:?}");
        assert_eq!((looks.classic.samples, looks.modern.mirror, looks.modern.screen_bound), (samples, mirror, screen_bound), "{options:?}");
        let mut world = World::new();
        let scene = world.spawn((Camera3d::default(), SceneView::default())).id();
        for (settings, look) in [(modern, looks.modern), (classic, looks.classic)] {
            assert_eq!((settings.msaa_samples(), ModernFlags::of(&settings, DebugView::Off).key.mirror), (look.samples, look.mirror), "{options:?}");
            world.insert_resource(settings);
            world.run_system_once(apply).expect("the options apply");
            assert_eq!(world.get::<NormalPrepass>(scene).is_some(), look.screen_bound, "{options:?}");
        }
    }
}

fn hud_view(look: HudLook) -> MeshPipelineKey {
    MeshPipelineKey::from_msaa_samples(look.samples) | MeshPipelineKey::from_target_format(look.format) | MeshPipelineKey::VIEW_PROJECTION_PERSPECTIVE
}

#[test]
fn only_a_view_in_one_of_the_two_modes_has_another_look() {
    let looks = looks(&[(MSAA, "4")]);
    assert_eq!(looks.switch_from(hud_view(looks.classic)).map(|switch| switch.look), Some(looks.modern));
    assert_eq!(looks.switch_from(hud_view(looks.modern)).map(|switch| switch.look), Some(looks.classic));
    for (format, samples) in [(TextureFormat::Rgba8UnormSrgb, 1), (TextureFormat::Rgba8UnormSrgb, 2), (TextureFormat::Rgba16Float, 4), (TextureFormat::Bgra8UnormSrgb, 4)] {
        assert!(looks.switch_from(hud_view(HudLook { format, samples, ..looks.classic })).is_none(), "{format:?}, samples {samples}");
    }
}

fn weapons() -> Vec<ActorLitMaterial> {
    let mut staged = weapon_section();
    staged.layers.params.stage_count = 1;
    let mut brightened = weapon_section();
    brightened.layers.pass = PassState { blend: Some(FrameBufferBlending::Brighten), ..PassState::default() };
    let alpha = |alpha_mode| SectionView { alpha_mode, ..weapon_section() };
    let sections = [weapon_section(), alpha(AlphaMode::Mask(0.5)), alpha(AlphaMode::Blend), SectionView { two_sided: true, ..weapon_section() }, staged, brightened];
    let mut looks: Vec<_> = sections.iter().map(|section| weapon_look(section, SceneLights::Used)).collect();
    let mut covered = looks[0].clone();
    covered.base.alpha_mode = AlphaMode::AlphaToCoverage;
    let mut in_scene = looks[0].clone();
    in_scene.extension.overlay = false;
    looks.extend([covered, in_scene]);
    looks
}

fn bound(app: &mut App, weapons: &[Handle<ActorLitMaterial>], look: HudLook, debug_views: bool) -> Vec<ActorLitMaterial> {
    app.insert_resource(ModernFlags { bits: 0, key: ModernKey { mirror: look.mirror, debug_views } });
    app.world_mut().resource_mut::<ScreenTexture>().image = look.screen_bound.then(Handle::default);
    for _ in 0..3 {
        app.update();
    }
    let materials = app.world().resource::<Assets<ActorLitMaterial>>();
    weapons.iter().map(|weapon| materials.get(weapon).expect("the weapon remains loaded").clone()).collect()
}

#[test]
fn the_prepared_keys_are_the_ones_weapons_draw_with_after_the_switch() {
    let world = skinned_world();
    let mesh = world.resource::<RenderAssets<RenderMesh>>().get(AssetId::<Mesh>::default()).expect("a skinned mesh");
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<ActorLitMaterial>().init_resource::<ScreenTexture>();
    add_modern_flags(&mut app);
    follow_atlas::<ScreenTexture>(&mut app);
    let mut materials = app.world_mut().resource_mut::<Assets<ActorLitMaterial>>();
    let handles: Vec<_> = weapons().into_iter().map(|look| materials.add(look)).collect();

    let mut no_normals = NO_NORMALS.to_vec();
    no_normals.push((MSAA, "4"));
    for options in [vec![], vec![(MSAA, "4")], vec![(MSAA, "4"), (MODERN_REFLECTIONS, "0")], no_normals] {
        let ModeLooks { classic, modern } = looks(&options);
        for debug_views in [false, true] {
            let [in_classic, in_modern] = [classic, modern].map(|look| bound(&mut app, &handles, look, debug_views));
            for (from, to, before, after) in [(classic, modern, &in_classic, &in_modern), (modern, classic, &in_modern, &in_classic)] {
                for (now, then) in before.iter().zip(after) {
                    let properties =
                        Arc::new(MaterialProperties { alpha_mode: now.alpha_mode(), material_key: ErasedMaterialKey::new(now.bind_group_data()), ..opaque() });
                    let draw = CarriedDraw { color: CachedRenderPipelineId::new(1), pass: OPAQUE_PASS, material: TypeId::of::<ActorLitMaterial>(), mesh, properties: &properties };
                    let view = hud_view(from);
                    assert_eq!(draw.key(view, properties.material_key.clone()), drawn_key(view, now));
                    let switch = looks(&options).switch_from(view).expect("a HUD in one of the two modes");
                    assert_eq!(draw.key_after(switch, HudMaterial::Actor), drawn_key(hud_view(to), then), "{options:?}, debug {debug_views}, {from:?}, {:?}", now.alpha_mode());
                }
            }
        }
    }
}

#[test]
fn only_standard_and_actor_materials_are_prepared() {
    assert_eq!(HudMaterial::of(TypeId::of::<StandardMaterial>()), Some(HudMaterial::Standard));
    assert_eq!(HudMaterial::of(TypeId::of::<ActorLitMaterial>()), Some(HudMaterial::Actor));
    assert_eq!(HudMaterial::of(TypeId::of::<MeshLitMaterial>()), None);
}

#[test]
fn a_standard_material_keeps_its_own_key() {
    let ModeLooks { classic, modern } = looks(&[(MSAA, "4")]);
    let plain = StandardMaterial { unlit: true, ..Default::default() };
    let bumped = StandardMaterial { normal_map_texture: Some(Handle::default()), cull_mode: None, depth_bias: 2.0, ..Default::default() };
    for look in [classic, modern] {
        for material in [&plain, &bumped] {
            let key = ErasedMaterialKey::new(material.bind_group_data());
            assert_eq!(look.material_key(HudMaterial::Standard, &key), key);
        }
    }
}

#[test]
fn masked_and_covered_draws_part_ways_only_with_multisampling() {
    let bits = |samples| [AlphaMode::Mask(0.5), AlphaMode::AlphaToCoverage].map(|mode| alpha_bits(mode, samples));
    let [masked, covered] = bits(1);
    assert_eq!(masked, covered);
    let [masked, covered] = bits(4);
    assert_ne!(masked, covered);
}

fn after_switch(color: Option<usize>) -> AfterSwitch {
    let key = drawn_key(MeshPipelineKey::NONE, &weapon_look(&weapon_section(), SceneLights::Used));
    AfterSwitch { key, color: color.map(CachedRenderPipelineId::new), depth_settled: false }
}

fn drawn(color: usize) -> (CachedRenderPipelineId, MeshPipelineKey) {
    (CachedRenderPipelineId::new(color), MeshPipelineKey::NONE)
}

fn plan(moment: Moment) -> Plan {
    let looks = looks(&[]);
    let switch = looks.switch_from(hud_view(looks.classic)).expect("a HUD in Classic");
    Plan { switch, moment, depth: None, pending: false }
}

#[test]
fn a_quiet_or_requested_frame_asks_for_one_missing_colour_and_no_depth() {
    let ready = |id: CachedRenderPipelineId| id.id() != 2;
    for moment in [Moment::Quiet, Moment::Requested] {
        let mut plan = plan(moment);
        assert!(!plan.see(drawn(1), OPAQUE_PASS, &after_switch(Some(11)), ready));
        assert!(!plan.pending);
        assert!(!plan.see(drawn(2), OPAQUE_PASS, &after_switch(None), ready));
        assert_eq!(plan.moment, moment);
        assert!(plan.see(drawn(3), OPAQUE_PASS, &after_switch(None), ready));
        assert!(!plan.see(drawn(4), OPAQUE_PASS, &after_switch(None), ready));
        assert!(plan.pending && plan.moment == Moment::Busy);
    }
}

#[test]
fn a_requested_frame_does_not_ask_again_for_a_reloading_colour() {
    for (color, pending) in [(12, true), (13, false)] {
        let mut plan = plan(Moment::Requested);
        assert!(!plan.see(drawn(1), OPAQUE_PASS, &after_switch(Some(color)), |id| id.id() != 12));
        assert_eq!((plan.pending, plan.moment), (pending, Moment::Requested));
    }
}

#[test]
fn a_busy_frame_still_reports_missing_colours_but_asks_for_none() {
    for (color, pending) in [(None, true), (Some(11), true), (Some(12), false)] {
        let mut plan = plan(Moment::Busy);
        assert!(!plan.see(drawn(1), OPAQUE_PASS, &after_switch(color), |id| id.id() != 11));
        assert_eq!(plan.pending, pending, "{color:?}");
    }
}

#[test]
fn one_ready_draw_does_not_hide_a_reloading_one() {
    let mut plan = plan(Moment::Quiet);
    for color in [11, 12, 13] {
        assert!(!plan.see(drawn(color - 10), OPAQUE_PASS, &after_switch(Some(color)), |id| id.id() != 12));
    }
    assert!(plan.pending);
}

#[test]
fn only_the_first_unsettled_opaque_draw_wants_a_depth_and_it_is_not_pending() {
    let mut plan = plan(Moment::Quiet);
    let settled = AfterSwitch { depth_settled: true, ..after_switch(Some(11)) };
    for (color, pass, after) in [(1, OPAQUE_PASS, settled), (2, 1, after_switch(Some(12))), (3, OPAQUE_PASS, after_switch(Some(13))), (4, OPAQUE_PASS, after_switch(Some(14)))] {
        assert!(!plan.see(drawn(color), pass, &after, |_| true));
    }
    assert_eq!(plan.depth, Some(drawn(3)));
    assert!(!plan.pending);
}

#[test]
fn new_options_forget_the_settled_draws_and_the_device_check() {
    let first = looks(&[]);
    let mut other = OtherMode::default();
    other.follow(first);
    for options in [&[(MSAA, "4")], &[(MODERN_REFLECTIONS, "0")]] {
        other.draws.insert(drawn(7), after_switch(Some(8)));
        other.supported = Some(true);
        let same = other.looks.expect("the followed options");
        other.follow(same);
        assert!(other.draws.contains_key(&drawn(7)) && other.supported.is_some());
        other.follow(looks(options));
        assert!(other.draws.is_empty() && other.supported.is_none(), "{options:?}");
    }
}

#[test]
fn a_restarted_renderer_forgets_the_settled_draws() {
    let mut app = slot_pass_app();
    let world = app.sub_app_mut(RenderApp).world_mut();
    for _ in 0..2 {
        world.run_schedule(RenderStartup);
        let mut other = world.resource_mut::<OtherMode>();
        assert!(other.draws.is_empty() && other.looks.is_none() && other.supported.is_none());
        other.follow(looks(&[]));
        other.supported = Some(true);
        other.draws.insert(drawn(7), after_switch(Some(8)));
    }
}
