use std::sync::Arc;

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
    let image = Handle::<Image>::default().id();
    assert_eq!(section_cast(AlphaMode::Opaque, None), Some(None));
    assert_eq!(section_cast(AlphaMode::Mask(0.5), Some(image)), Some(Some((image, 0.5))));
    assert_eq!(section_cast(AlphaMode::Mask(0.5), None), Some(None));
    assert_eq!(section_cast(AlphaMode::Mask(2.0), Some(image)), None);
    assert_eq!(section_cast(AlphaMode::Blend, Some(image)), None);
    assert_eq!(section_cast(AlphaMode::Add, None), None);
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
    app.update();
    let world = app.world();
    let cuts: Vec<_> = world.resource::<RestingProps>().0.iter().map(|prop| prop.caster.cut).collect();
    assert_eq!((cuts, world.resource::<Relisted>().0), (vec![cut], relisted));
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
