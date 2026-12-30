use std::sync::Arc;

use bevy::asset::Handle;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::color::Color;
use bevy::mesh::Mesh3d;
use p2_assets::combiner::{Combine, Stage, StageProgram};

use super::*;
use crate::lighting::actor_light::ActorLitMaterial;
use crate::lighting::lamps::LampAtlas;
use crate::world::blended::BlendedMaterial;
use crate::world::components::RESTING_PROP_LAYER;
use crate::world::mesh_light::MeshLitMaterial;
use crate::world::scene::{MaterialImages, SectionView};
use crate::world::shader_layers::{StageCoords, StageImages, StageRole, StageSlot};
use crate::world::view::tests::view_app;
use crate::world::view::{ActorLook, ActorMaterials, SectionMaterial, SwitchedLook, restyle_switched};

#[test]
fn a_section_casts_as_the_static_atlas_takes_it() {
    let mut store = Assets::<StandardMaterial>::default();
    let image = Handle::<Image>::default();
    let masked = CasterCut { image: image.id(), cutoff: 0.5, uv: [Vec4::X, Vec4::Y] };
    for (alpha_mode, texture, expected) in [
        (AlphaMode::Opaque, None, SectionCast::Solid),
        (AlphaMode::Mask(0.5), Some(image.clone()), SectionCast::Masked(masked)),
        (AlphaMode::Mask(0.5), None, SectionCast::Solid),
        (AlphaMode::Mask(2.0), Some(image.clone()), SectionCast::Skip),
        (AlphaMode::Blend, Some(image), SectionCast::Skip),
        (AlphaMode::Add, None, SectionCast::Skip),
    ] {
        let handle = store.add(StandardMaterial { alpha_mode, base_color_texture: texture, ..Default::default() });
        assert_eq!(cast_inputs(handle.id(), Some(&store), None), Some(expected), "{alpha_mode:?}");
    }
}

#[test]
fn a_mask_without_a_picture_tests_the_tint_against_solid_white() {
    use SectionCast::{Skip, Solid};

    let mut store = Assets::<StandardMaterial>::default();
    for (cutoff, alpha, expected) in [(0.5, 0.25, Skip), (0.5, 0.5, Solid), (0.0, 0.0, Solid), (2.0, 2.0, Skip)] {
        let handle = store.add(StandardMaterial { alpha_mode: AlphaMode::Mask(cutoff), base_color: Color::linear_rgba(1.0, 1.0, 1.0, alpha), ..Default::default() });
        assert_eq!(cast_inputs(handle.id(), Some(&store), None), Some(expected), "cutoff {cutoff}, alpha {alpha}");
    }
}

#[derive(Resource, Default)]
struct Relisted(bool);

fn note_relisting(casts: SectionCasts, mut changes: SectionChanges, draws: Query<Entity, With<FollowActor>>, mut used: Local<CastMaterials>, mut relisted: ResMut<Relisted>) {
    relisted.0 = changes.any(&used, &|_| false);
    if relisted.0 {
        used.clear();
        used.extend(draws.iter().flat_map(|draw| casts.materials(draw)));
    }
}

fn resting_app() -> App {
    let mut app = view_app();
    app.init_resource::<LampAtlas>().init_resource::<RestingProps>().init_resource::<Relisted>();
    app.add_systems(PostUpdate, (note_relisting, list_resting_props).after(AssetEventSystems));
    app.update();
    app
}

fn staged_cutout(app: &mut App, no_scene_lights: bool) -> (Handle<Image>, SectionView) {
    let [flat, film] = [(); 2].map(|()| app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let texture = Some(StageSlot { slot: 1, coords: StageCoords::Inherited, uv: Vec::new(), size: [64.0; 2] });
    let stages = StageImages {
        role: StageRole::Diffuse,
        program: StageProgram { stages: vec![Stage { texture, color: Combine::PASS, alpha: Combine::PASS }], factor: None },
        textures: vec![film],
        cube: None,
        vertex_opacity: false,
        glow_mask: false,
    };
    let section = SectionView::textured(Handle::default(), Some(MaterialImages { image: flat.clone(), stages: Some(Arc::new(stages)), ..Default::default() }));
    (flat, SectionView { alpha_mode: AlphaMode::Mask(0.25), no_scene_lights, ..section })
}

fn spawn_prop(app: &mut App, section: &SectionView) -> (Entity, SectionMaterial) {
    let world = app.world_mut();
    let mut stores = bevy::ecs::system::SystemState::<ActorMaterials>::new(world);
    let material = stores.get_mut(world).unwrap().material(ActorLook::Spawned, section);
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let prop = world.spawn((Mesh3d::default(), follow, Aabb::default(), RenderLayers::layer(RESTING_PROP_LAYER))).id();
    material.insert(&mut world.commands().entity(prop));
    world.flush();
    (prop, material)
}

fn edit(app: &mut App, material: &SectionMaterial, change: impl FnOnce(&mut StandardMaterial)) {
    let world = app.world_mut();
    match material {
        SectionMaterial::Blended(handle) => change(&mut world.resource_mut::<Assets<BlendedMaterial>>().get_mut(handle).unwrap().base),
        SectionMaterial::MeshLit(handle) => change(&mut world.resource_mut::<Assets<MeshLitMaterial>>().get_mut(handle).unwrap().base),
        _ => panic!("the stages need a layered material"),
    }
}

fn check_next_frame(app: &mut App, cut: Option<(AssetId<Image>, f32)>, relisted: bool) {
    let expected = cut.map(|(image, cutoff)| CasterCut { image, cutoff, uv: [Vec4::X, Vec4::Y] });
    assert_eq!(next_cuts(app), (vec![expected], relisted));
}

#[test]
fn a_staged_cutout_casts_through_its_flat_image_and_a_live_tint_lists_nothing_again() {
    for no_scene_lights in [false, true] {
        let mut app = resting_app();
        let (flat, section) = staged_cutout(&mut app, no_scene_lights);
        let (_, material) = spawn_prop(&mut app, &section);
        edit(&mut app, &material, |base| assert_eq!(base.base_color_texture, None));
        check_next_frame(&mut app, Some((flat.id(), 0.25)), true);
        for red in [0.25, 0.5] {
            edit(&mut app, &material, |base| base.base_color = Color::linear_rgb(red, 1.0, 1.0));
            check_next_frame(&mut app, Some((flat.id(), 0.25)), false);
        }
        edit(&mut app, &material, |base| base.alpha_mode = AlphaMode::Mask(0.75));
        check_next_frame(&mut app, Some((flat.id(), 0.75)), true);
        edit(&mut app, &material, |base| base.alpha_mode = AlphaMode::Opaque);
        check_next_frame(&mut app, None, true);
    }
}

#[test]
fn live_tint_alpha_moves_the_cutout_threshold_and_can_hide_the_shadow() {
    for no_scene_lights in [false, true] {
        let mut app = resting_app();
        let (flat, section) = staged_cutout(&mut app, no_scene_lights);
        let (_, material) = spawn_prop(&mut app, &section);
        check_next_frame(&mut app, Some((flat.id(), 0.25)), true);
        for (red, alpha, cutoff, relisted) in [
            (1.0, 0.5, Some(0.5), true),
            (0.5, 0.5, Some(0.5), false),
            (0.5, 0.25, Some(1.0), true),
            (0.5, 0.125, None, true),
            (1.0, 0.125, None, false),
            (1.0, 1.0, Some(0.25), true),
            (1.0, 0.0, None, true),
            (1.0, 0.5, Some(0.5), true),
        ] {
            edit(&mut app, &material, |base| base.base_color = Color::linear_rgba(red, 1.0, 1.0, alpha));
            if let Some(cutoff) = cutoff {
                check_next_frame(&mut app, Some((flat.id(), cutoff)), relisted);
            } else {
                app.update();
                assert!(app.world().resource::<RestingProps>().0.is_empty(), "alpha {alpha}");
                assert_eq!(app.world().resource::<Relisted>().0, relisted, "red {red}, alpha {alpha}");
            }
        }
    }
}

#[test]
fn a_resting_cutout_tracks_the_draws_affine_and_divided_coordinates() {
    use bevy::math::{Affine2, Vec2};

    let mut app = resting_app();
    let (flat, section) = staged_cutout(&mut app, false);
    let (_, material) = spawn_prop(&mut app, &section);
    check_next_frame(&mut app, Some((flat.id(), 0.25)), true);
    let SectionMaterial::Blended(handle) = material else { panic!("expected a layered prop") };
    let affine = Affine2::from_cols(Vec2::new(0.5, 2.0), Vec2::new(-1.0, 0.25), Vec2::new(0.125, -0.75));
    let regular = [Vec4::new(0.5, -1.0, 0.125, 0.0), Vec4::new(2.0, 0.25, -0.75, 0.0)];
    let divided = [Vec4::new(0.2, 0.3, 0.4, 0.5), Vec4::new(0.6, 0.7, 0.8, -0.1)];
    for (transform, rows, expected, relisted) in [
        (affine, [Vec4::ZERO; 2], regular, true),
        (affine, [Vec4::ZERO; 2], regular, false),
        (Affine2::IDENTITY, divided, divided, true),
        (Affine2::IDENTITY, divided, divided, false),
        (Affine2::IDENTITY, [Vec4::ZERO; 2], [Vec4::X, Vec4::Y], true),
    ] {
        {
            let mut store = app.world_mut().resource_mut::<Assets<BlendedMaterial>>();
            let mut draw = store.get_mut(&handle).unwrap();
            draw.base.uv_transform = transform;
            [draw.extension.layers.base_u, draw.extension.layers.base_v] = rows;
        }
        app.update();
        let held = &app.world().resource::<RestingProps>().0;
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].caster.cut, Some(CasterCut { image: flat.id(), cutoff: 0.25, uv: expected }));
        assert_eq!(app.world().resource::<Relisted>().0, relisted);
    }
}

#[test]
fn a_relit_copy_casts_through_the_same_image_until_its_material_is_gone() {
    let mut app = resting_app();
    let (flat, section) = staged_cutout(&mut app, false);
    let (prop, material) = spawn_prop(&mut app, &section);
    check_next_frame(&mut app, Some((flat.id(), 0.25)), true);

    let world = app.world_mut();
    let base = section.layers.lit(StandardMaterial { alpha_mode: section.alpha_mode, ..Default::default() });
    let lit = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting::new(&section.layers) });
    world.resource_mut::<AnimatedMaterials>().alias((&material).into(), MaterialId::ActorLit(lit.id()));
    world.entity_mut(prop).remove::<MeshMaterial3d<BlendedMaterial>>().insert(MeshMaterial3d(lit.clone()));
    check_next_frame(&mut app, Some((flat.id(), 0.25)), true);
    check_next_frame(&mut app, Some((flat.id(), 0.25)), false);

    app.world_mut().resource_mut::<Assets<ActorLitMaterial>>().remove(&lit);
    check_next_frame(&mut app, None, true);
    assert!(app.world().resource::<AnimatedMaterials>().stage_base(MaterialId::ActorLit(lit.id())).is_none());
}

#[test]
fn a_switch_between_stages_and_a_flat_look_lists_again_only_for_another_cutoff() {
    let mut app = resting_app();
    let (flat, mut staged) = staged_cutout(&mut app, false);
    staged.layers.params.mark_switchable();
    spawn_prop(&mut app, &staged);
    check_next_frame(&mut app, Some((flat.id(), 0.25)), true);
    let plain = |alpha_mode| SectionView { alpha_mode, ..SectionView::textured(Handle::default(), None) };
    let mut was = staged.clone();
    for (now, cut, relisted) in [
        (plain(AlphaMode::Mask(0.25)), Some((flat.id(), 0.25)), false),
        (staged.clone(), Some((flat.id(), 0.25)), false),
        (plain(AlphaMode::Mask(0.75)), Some((flat.id(), 0.75)), true),
        (plain(AlphaMode::Opaque), None, true),
        (staged, Some((flat.id(), 0.25)), true),
    ] {
        restyle_switched(app.world_mut(), &[(flat.id(), SwitchedLook { was, now: now.clone() })].into());
        check_next_frame(&mut app, cut, relisted);
        was = now;
    }
}

fn opacity_cutout(app: &mut App, change: fn(&mut StageProgram<StageSlot>)) -> ([AssetId<Image>; 2], SectionView) {
    use p2_assets::combiner::Input;

    let [flat, color, holes] = [(); 3].map(|()| app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let [first, second] = [1, 2].map(|slot| StageSlot { slot, coords: StageCoords::Inherited, uv: Vec::new(), size: [64.0; 2] });
    let mut program = StageProgram::bitmap(first).with_opacity(Input::Bitmap(second)).unwrap();
    change(&mut program);
    let ids = [flat.id(), holes.id()];
    let stages = StageImages { role: StageRole::Diffuse, program, textures: vec![color, holes], cube: None, vertex_opacity: false, glow_mask: false };
    let section = SectionView::textured(Handle::default(), Some(MaterialImages { image: flat, stages: Some(Arc::new(stages)), ..Default::default() }));
    (ids, SectionView { alpha_mode: AlphaMode::Mask(0.25), ..section })
}

fn next_cuts(app: &mut App) -> (Vec<Option<CasterCut>>, bool) {
    app.update();
    let world = app.world();
    (world.resource::<RestingProps>().0.iter().map(|prop| prop.caster.cut).collect(), world.resource::<Relisted>().0)
}

#[test]
fn a_resting_cutout_uses_the_opacity_stage_image_and_coordinates() {
    use bevy::math::{Affine2, Vec2};
    use p2_assets::combiner::StageOp;

    let still = [Vec4::X, Vec4::Y];
    let turned = [Vec4::new(0.5, -1.0, 0.125, 0.0), Vec4::new(2.0, 0.25, -0.75, 0.0)];
    let divided = [Vec4::new(0.2, 0.3, 0.4, 0.5), Vec4::new(0.6, 0.7, 0.8, -0.1)];
    let turn = Affine2::from_cols(Vec2::new(0.5, 2.0), Vec2::new(-1.0, 0.25), Vec2::new(0.125, -0.75));
    let cases: [(&str, fn(&mut StageProgram<StageSlot>), bool); 7] = [
        ("plain opacity", |_| {}, true),
        ("second argument", |program| {
            let alpha = &mut program.stages[1].alpha;
            alpha.op = StageOp::SelectArg2;
            std::mem::swap(&mut alpha.arg1, &mut alpha.arg2);
        }, true),
        ("unchanged alpha", |p| p.stages.push(Stage { texture: None, color: Combine::PASS, alpha: Combine::PASS }), true),
        ("mixed opacity", |program| program.stages[1].alpha.op = StageOp::Modulate, false),
        ("environment map", |program| program.stages[1].texture.as_mut().unwrap().coords = StageCoords::WorldEnvMap, false),
        ("inverted opacity", |program| program.stages[1].alpha.arg1.complement = true, false),
        ("second UV set", |program| program.stages[1].texture.as_mut().unwrap().coords = StageCoords::Stream(1), false),
    ];
    for (name, change, reads_stage) in cases {
        let mut app = resting_app();
        let ([flat, holes], section) = opacity_cutout(&mut app, change);
        let (_, material) = spawn_prop(&mut app, &section);
        let SectionMaterial::Blended(handle) = material else { panic!("expected a layered prop") };
        for (step, (base, base_rows, stage_rows, stage_relists, base_relists)) in [
            (Affine2::IDENTITY, still, still, true, true),
            (Affine2::IDENTITY, still, turned, true, false),
            (Affine2::IDENTITY, still, turned, false, false),
            (Affine2::IDENTITY, still, divided, true, false),
            (turn, turned, divided, false, true),
        ].into_iter().enumerate() {
            {
                let mut store = app.world_mut().resource_mut::<Assets<BlendedMaterial>>();
                let mut draw = store.get_mut(&handle).unwrap();
                draw.base.uv_transform = base;
                let stages = &mut draw.extension.layers.stages;
                stages[0].u.z = step as f32;
                [stages[1].u, stages[1].v] = stage_rows;
            }
            let (image, uv, relisted) = if reads_stage { (holes, stage_rows, stage_relists) } else { (flat, base_rows, base_relists) };
            let expected = vec![Some(CasterCut { image, cutoff: 0.25, uv })];
            assert_eq!(next_cuts(&mut app), (expected, relisted), "{name}, step {step}");
        }
    }
}

#[test]
fn a_relit_copy_samples_the_same_opacity_stage_with_its_own_rows() {
    let mut app = resting_app();
    let ([_, holes], section) = opacity_cutout(&mut app, |_| {});
    let (prop, material) = spawn_prop(&mut app, &section);
    let cut = |uv| vec![Some(CasterCut { image: holes, cutoff: 0.25, uv })];
    assert_eq!(next_cuts(&mut app), (cut([Vec4::X, Vec4::Y]), true));

    let rows = [Vec4::new(0.5, 0.0, 0.25, 0.0), Vec4::new(0.0, 2.0, 0.75, 0.0)];
    let mut layers = section.layers.clone();
    [layers.params.stages[1].u, layers.params.stages[1].v] = rows;
    let world = app.world_mut();
    let base = layers.lit(StandardMaterial { alpha_mode: section.alpha_mode, ..Default::default() });
    let lit = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting::new(&layers) });
    world.resource_mut::<AnimatedMaterials>().alias((&material).into(), MaterialId::ActorLit(lit.id()));
    world.entity_mut(prop).remove::<MeshMaterial3d<BlendedMaterial>>().insert(MeshMaterial3d(lit));
    assert_eq!(next_cuts(&mut app), (cut(rows), true));
    assert_eq!(next_cuts(&mut app), (cut(rows), false));
}
