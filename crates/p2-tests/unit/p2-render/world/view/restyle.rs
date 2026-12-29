use std::marker::PhantomData;

use bevy::asset::uuid::Uuid;
use bevy::asset::{Asset, AssetApp, AssetPlugin};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use p2_assets::combiner::StageProgram;

use super::*;
use crate::lighting::lamps::{LampBound, LampBuffers, MaterialAtlas, MaterialSlot, follow_atlas};
use crate::modern::{MODERN_FLAGS, ModernBound, ModernFlags, ModernKey, add_modern_flags};
use crate::world::shader_layers::{PassState, StageCoords, StageImages, StageRole};

#[derive(Resource)]
struct LiveLamps {
    atlas: Handle<Image>,
    buffers: LampBuffers,
}

impl MaterialAtlas for LiveLamps {
    const SLOT: MaterialSlot = MaterialSlot::Occlusion;

    fn wanted(&self) -> Option<Handle<Image>> {
        Some(self.atlas.clone())
    }

    fn bound_buffers(&self) -> Option<LampBuffers> {
        Some(self.buffers.clone())
    }
}

fn handle<A: Asset>(id: u128) -> Handle<A> {
    Handle::Uuid(Uuid::from_u128(id), PhantomData)
}

fn drawn_with(layers: Layers) -> SectionView {
    SectionView { layers, ..SectionView::textured(Handle::default(), None) }
}

fn old_look() -> Layers {
    let images = StageImages { role: StageRole::Diffuse, program: StageProgram { stages: Vec::new(), factor: None }, textures: vec![handle(10), handle(11)], cube: Some(handle(12)), vertex_opacity: false, glow_mask: false };
    Layers {
        detail: Some(handle(13)),
        specular: Some(handle(14)),
        flat_specular: Some(handle(15)),
        params: ShaderLayers { detail: Vec4::splat(2.0), moving_row: 3, blend_cutoff: 0.25, ..Default::default() },
        stages: Some(Staged { images: Arc::new(images), outer_uv: Vec::new(), inherited: StageCoords::Inherited, tint: [1.0; 4] }),
        pass: PassState { depth_write: Some(false), no_depth_test: true, wire: true, ..Default::default() },
        ..Default::default()
    }
}

fn new_look() -> Layers {
    Layers {
        detail: Some(handle(20)),
        flat_specular: Some(handle(21)),
        params: ShaderLayers { detail: Vec4::splat(5.0), blend_cutoff: 0.5, ..Default::default() },
        pass: PassState { depth_write: Some(true), ..Default::default() },
        ..Default::default()
    }
}

fn assert_switch_keeps_live_bindings<E>(extension: fn(&Layers, Option<Handle<Image>>) -> E)
where
    E: MaterialExtension + LampBound + ModernBound + PartialEq + std::fmt::Debug,
{
    let buffers = LampBuffers { book: handle(30), lists: handle(31), states: handle(32), bins: handle(33) };
    let key = ModernKey { mirror: true, debug_views: true };
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<ExtendedMaterial<StandardMaterial, E>>();
    add_modern_flags(&mut app);
    follow_atlas::<LiveLamps>(&mut app);
    app.insert_resource(ModernFlags { bits: 1, key }).insert_resource(LiveLamps { atlas: handle(34), buffers: buffers.clone() });

    let image: Handle<Image> = handle(1);
    let base = StandardMaterial {
        base_color_texture: Some(image.clone()),
        normal_map_texture: Some(handle(35)),
        specular_tint_texture: Some(handle(36)),
        ..Default::default()
    };
    let material = app.world_mut().resource_mut::<Assets<ExtendedMaterial<StandardMaterial, E>>>().add(ExtendedMaterial { base, extension: extension(&old_look(), Some(handle(16))) });
    for _ in 0..3 {
        app.update();
    }

    let assert_drawn = |app: &App, layers: &Layers, moving: Option<Handle<Image>>| {
        let drawn = app.world().resource::<Assets<ExtendedMaterial<StandardMaterial, E>>>().get(&material).unwrap();
        assert_eq!(drawn.extension.lamp_buffers(), buffers);
        assert_eq!(drawn.extension.modern_binding(), (&MODERN_FLAGS, key));
        assert_eq!(drawn.base.occlusion_texture, Some(handle(34)));
        assert_eq!(drawn.base.normal_map_texture, Some(handle(35)));
        assert_eq!(drawn.base.specular_tint_texture, Some(handle(36)));
        let mut expected = extension(layers, moving);
        expected.bind_lamp_buffers(&buffers);
        expected.bind_modern(key);
        assert_eq!(drawn.extension, expected);
    };
    assert_drawn(&app, &old_look(), Some(handle(16)));

    let look = SwitchedLook { was: drawn_with(old_look()), now: drawn_with(new_look()) };
    restyle_switched(app.world_mut(), &[(image.id(), look)].into());
    assert_drawn(&app, &new_look(), None);
    app.update();
    assert_drawn(&app, &new_look(), None);
}

#[test]
fn replacing_a_movie_texture_rebinds_every_pass_that_samples_it() {
    use bevy::asset::AssetEvent;
    use bevy::ecs::message::Messages;
    use crate::effects::particle_material::ParticleMaterial;

    fn modified<M: Asset>(app: &mut App) -> HashSet<AssetId<M>> {
        app.world_mut().resource_mut::<Messages<AssetEvent<M>>>().drain().filter_map(|event| {
            if let AssetEvent::Modified { id } = event { Some(id) } else { None }
        }).collect()
    }

    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<BlendedMaterial>().init_asset::<TerrainMaterial>().init_asset::<ParticleMaterial>();
    let movie: Handle<Image> = handle(1);
    let mut materials = app.world_mut().resource_mut::<Assets<BlendedMaterial>>();
    let bound = [0, 1, 2, 3, 4, 5].map(|slot| {
        let mut material = BlendedMaterial::default();
        let texture = Some(movie.clone());
        match slot {
            0 => material.base.base_color_texture = texture,
            1 => material.base.emissive_texture = texture,
            2 => material.extension.detail = texture,
            3 => material.extension.flat_specular = texture,
            4 => material.extension.stage_0 = texture,
            _ => material.extension.stage_7 = texture,
        }
        materials.add(material)
    });
    let _unchanged = materials.add(BlendedMaterial::default());
    let terrain = TerrainMaterial { extension: TerrainLayers { texture_3: Some(movie.clone()), ..Default::default() }, ..Default::default() };
    let terrain = app.world_mut().resource_mut::<Assets<TerrainMaterial>>().add(terrain);
    let particle = app.world_mut().resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(movie.clone(), &Default::default()));
    app.update();
    rebind_materials(app.world_mut(), &[movie.id()].into());
    app.update();
    assert_eq!(modified::<BlendedMaterial>(&mut app), bound.iter().map(Handle::id).collect());
    assert_eq!(modified::<TerrainMaterial>(&mut app), [terrain.id()].into());
    assert_eq!(modified::<ParticleMaterial>(&mut app), [particle.id()].into());
}

#[test]
fn a_switched_lightmapped_material_keeps_its_live_bindings() {
    assert_switch_keeps_live_bindings(|layers, moving| BakedLight { sky: true, moving, ..BakedLight::new(layers) });
}

#[test]
fn a_switched_mesh_lit_material_keeps_its_live_bindings() {
    assert_switch_keeps_live_bindings(|layers, moving| DynamicLit { sky: true, moving, ..DynamicLit::new(layers) });
}

#[test]
fn a_switched_blended_material_keeps_its_live_bindings() {
    assert_switch_keeps_live_bindings(|layers, moving| OpaqueDecals { sky: true, moving, ..OpaqueDecals::new(layers) });
}

#[test]
fn a_switched_relit_actor_keeps_its_overlay_and_light_buffers() {
    assert_switch_keeps_live_bindings(|layers, moving| HardwareLighting {
        sky: true,
        moving,
        overlay: true,
        actor_lights: handle(42),
        ..HardwareLighting::new(layers)
    });
}
