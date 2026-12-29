use super::*;
use bevy::app::SubApp;
use bevy::asset::{Asset, AssetApp, AssetId, AssetPlugin, Assets, Handle, RenderAssetUsages};
use bevy::material::descriptor::BindGroupLayoutDescriptor;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts};
use bevy::pbr::{Material, alpha_mode_pipeline_key};
use bevy::render::RenderStartup;
use bevy::render::batching::gpu_preprocessing::IndirectParametersBuffersSettings;
use bevy::render::mesh::RenderMeshBufferInfo;
use bevy::render::render_resource::FragmentState;
use bevy::render::view::Msaa;
use p2_assets::{FrameBufferBlending, Influence, SkelMeshSection, SkeletalMesh, Wedge};
use p2_math::{Rotator, Vector};

use crate::lighting::lamps::follow_atlas;
use crate::modern::add_modern_flags;
use crate::world::scene::SectionView;
use crate::world::shader_layers::{Layers, PassState};
use crate::world::view::{SceneLights, section_standard};

#[test]
fn carried_views_only_start_a_new_depth_group_for_an_explicit_clear() {
    let slots = [
        CarriedSlot { slot: 1, fov: 1.0, clear_z: true },
        CarriedSlot { slot: 2, fov: 1.3, clear_z: false },
        CarriedSlot { slot: 3, fov: 1.3, clear_z: true },
    ];
    let groups = |slots: &[CarriedSlot]| depth_groups(slots).map(|(group, slot)| (slot.slot, group)).collect::<Vec<_>>();
    assert_eq!(groups(&slots), [(1, 0), (2, 0), (3, 1)]);
    assert_eq!(groups(&slots[1..]), [(2, 0), (3, 1)]);
    assert!(groups(&[]).is_empty());
}

#[test]
fn hud_depth_shares_fragment_variants_but_preserves_vertex_and_raster_state() {
    let mut depth = DepthOnlyPipelines::default();
    let mut color = RenderPipelineDescriptor { label: Some("first".into()), fragment: Some(FragmentState::default()), ..Default::default() };
    let id = CachedRenderPipelineId::new;
    depth.register(id(1), &color, |d| {
        assert!(d.fragment.is_none());
        id(10)
    });
    color.label = Some("second".into());
    color.fragment.as_mut().unwrap().shader_defs.push("FRAGMENT_ONLY".into());
    depth.register(id(2), &color, |_| panic!("same depth queued twice"));
    color.vertex.shader_defs.push("SKINNED".into());
    depth.register(id(3), &color, |_| id(11));
    color.primitive.unclipped_depth = true;
    depth.register(id(4), &color, |_| id(12));
    assert_eq!(depth.unique.len(), 3);
    assert_eq!([1, 2, 3, 4].map(|i| depth.by_color[&id(i)].id()), [10, 10, 11, 12]);
}

#[test]
fn hud_depth_is_queued_again_for_another_material_layout() {
    let mut depth = DepthOnlyPipelines::default();
    let id = CachedRenderPipelineId::new;
    let color = |material: &'static str| RenderPipelineDescriptor { layout: vec![BindGroupLayoutDescriptor::new(material, &[])], ..Default::default() };
    depth.register(id(1), &color("standard"), |_| id(10));
    depth.register(id(2), &color("actor_lit"), |_| id(11));
    depth.register(id(3), &color("actor_lit"), |_| panic!("same depth queued twice"));
    assert_eq!([1, 2, 3].map(|i| depth.by_color[&id(i)].id()), [10, 11, 11]);
}

#[test]
fn a_restarted_renderer_forgets_the_depth_pipelines_and_keeps_the_draw_function() {
    let mut app = App::new();
    let mut render = SubApp::new();
    render.insert_resource(IndirectParametersBuffersSettings { allow_copies_from_indirect_parameter_buffers: false });
    app.insert_sub_app(RenderApp, render);
    app.add_plugins(SlotPassPlugin);
    app.finish();
    let world = app.sub_app_mut(RenderApp).world_mut();
    let id = CachedRenderPipelineId::new;
    for depth_id in [10, 20] {
        world.run_schedule(RenderStartup);
        let mut depth = world.resource_mut::<DepthOnlyPipelines>();
        assert!(depth.by_color.is_empty() && depth.unique.is_empty());
        depth.register(id(1), &RenderPipelineDescriptor::default(), |_| id(depth_id));
        assert_eq!(depth.by_color[&id(1)].id(), depth_id);
        assert!(world.resource::<DrawFunctions<OverlayItem>>().read().get_id::<DrawOverlay>().is_some());
    }
}

const CLASSIC: ModernKey = ModernKey { mirror: false, debug_views: false };
const MODERN: ModernKey = ModernKey { mirror: true, debug_views: false };

fn hud_view(format: TextureFormat) -> MeshPipelineKey {
    MeshPipelineKey::from_msaa_samples(1) | MeshPipelineKey::from_target_format(format) | MeshPipelineKey::DEPTH_PREPASS
}

fn triangles() -> BaseMeshPipelineKey {
    BaseMeshPipelineKey::from_primitive_topology_and_strip_index(PrimitiveTopology::TriangleList, None)
}

fn weapon_section() -> SectionView {
    SectionView { texture: Some(Handle::default()), ..SectionView::textured(Handle::default(), None) }
}

fn weapon_look(section: &SectionView, lights: SceneLights) -> ActorLitMaterial {
    ActorLitMaterial { base: section.layers.lit(section_standard(section, lights)), extension: HardwareLighting { overlay: true, ..HardwareLighting::new(&section.layers) } }
}

fn drawn_key(view: MeshPipelineKey, material: &ActorLitMaterial) -> ErasedMaterialPipelineKey {
    let alpha = alpha_mode_pipeline_key(material.alpha_mode(), &Msaa::from_samples(view.msaa_samples()));
    ErasedMaterialPipelineKey {
        type_id: TypeId::of::<ActorLitMaterial>(),
        mesh_key: ErasedMeshPipelineKey::new(view | MeshPipelineKey::from_bits_retain(triangles().bits()) | alpha),
        material_key: ErasedMaterialKey::new(material.bind_group_data()),
    }
}

fn hud_id(main: Entity) -> RetainedViewEntity {
    RetainedViewEntity::new(MainEntity::from(main), None, 0)
}

fn warmed_look(world: &World, view: MeshPipelineKey) -> CarriedLook {
    let mesh = view | MeshPipelineKey::from_bits_retain(triangles().bits());
    CarriedLook::from_view(world, hud_id(Entity::PLACEHOLDER), mesh).expect("the modern flags")
}

fn warmed_key(world: &World, view: MeshPipelineKey) -> ErasedMaterialPipelineKey {
    warmed_look(world, view).pipeline_key()
}

#[test]
fn the_warmed_keys_are_the_ones_opaque_and_masked_weapons_draw_with() {
    let sections = [
        weapon_section(),
        SectionView { texture: None, tint: [0.2, 0.4, 0.6, 1.0], ..weapon_section() },
        SectionView { glow: Some(Handle::default()), fullbright: true, ..weapon_section() },
        SectionView { layers: Layers::new(Some(Handle::default()), 0.5, None, Vec::new(), false), ..weapon_section() },
        SectionView { alpha_mode: AlphaMode::Mask(0.5), ..weapon_section() },
        SectionView { alpha_mode: AlphaMode::Mask(2.0), glow: Some(Handle::default()), ..weapon_section() },
    ];
    let views = [TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgba16Float].map(hud_view);
    for key in [CLASSIC, MODERN, ModernKey { debug_views: true, ..MODERN }] {
        let mut app = App::new();
        app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<ActorLitMaterial>().init_resource::<ScreenTexture>();
        add_modern_flags(&mut app);
        follow_atlas::<ScreenTexture>(&mut app);
        app.insert_resource(ModernFlags { bits: 0, key });
        let mut materials = app.world_mut().resource_mut::<Assets<ActorLitMaterial>>();
        let weapons: Vec<_> = sections.iter().flat_map(|section| [SceneLights::Used, SceneLights::Ignored].map(|lights| weapon_look(section, lights))).map(|look| materials.add(look)).collect();
        let mut warmed = Vec::new();
        for screen in [None, Some(Handle::default()), None] {
            app.world_mut().resource_mut::<ScreenTexture>().image.clone_from(&screen);
            for _ in 0..3 {
                app.update();
            }
            let world = app.world();
            let materials = world.resource::<Assets<ActorLitMaterial>>();
            for handle in &weapons {
                let weapon = materials.get(handle).expect("the weapon remains loaded");
                assert_eq!((&weapon.base.normal_map_texture, weapon.extension.modern), (&screen, key));
                for view in views {
                    let look = warmed_look(world, view);
                    let look = if weapon.alpha_mode() == AlphaMode::Opaque { look } else { look.masked() };
                    assert_eq!(drawn_key(view, weapon), look.pipeline_key(), "{key:?}, {:?}, screen {}", weapon.alpha_mode(), screen.is_some());
                }
            }
            warmed.push(warmed_key(world, views[0]));
        }
        assert_ne!(warmed[0], warmed[1], "{key:?}");
        assert_eq!(warmed[0], warmed[2], "{key:?}");
    }
}

#[test]
fn the_warmed_keys_are_not_shared_with_other_looks() {
    let view = hud_view(TextureFormat::Rgba16Float);
    let mut world = World::new();
    world.insert_resource(ModernFlags { bits: 0, key: MODERN });
    let warmed = warmed_key(&world, view);
    let look = |section: SectionView| {
        let look = weapon_look(&section, SceneLights::Used);
        ActorLitMaterial { extension: HardwareLighting { modern: MODERN, ..look.extension }, ..look }
    };
    let plain = look(weapon_section());
    assert_eq!(drawn_key(view, &plain), warmed);
    let mut staged = weapon_section();
    staged.layers.params.stage_count = 1;
    let mut brightened = weapon_section();
    brightened.layers.pass = PassState { blend: Some(FrameBufferBlending::Brighten), ..PassState::default() };
    let extended = |extension: HardwareLighting| ActorLitMaterial { extension, ..plain.clone() };
    let masked = drawn_key(view, &look(SectionView { alpha_mode: AlphaMode::Mask(0.5), ..weapon_section() }));
    assert_ne!(masked, warmed);
    assert_eq!(masked, warmed_look(&world, view).masked().pipeline_key());
    let others = [
        ("blended", look(SectionView { alpha_mode: AlphaMode::Blend, ..weapon_section() })),
        ("two-sided", look(SectionView { two_sided: true, ..weapon_section() })),
        ("staged", look(staged)),
        ("special pass", look(brightened)),
        ("transmissive", ActorLitMaterial { base: StandardMaterial { specular_transmission: 1.0, ..plain.base.clone() }, ..plain.clone() }),
        ("in the world", extended(HardwareLighting { overlay: false, ..plain.extension.clone() })),
        ("in the sky", extended(HardwareLighting { sky: true, ..plain.extension.clone() })),
        ("classic", extended(HardwareLighting { modern: CLASSIC, ..plain.extension.clone() })),
    ];
    for (name, other) in &others {
        let key = drawn_key(view, other);
        assert!(key != warmed && key != masked, "{name}");
    }
    assert_ne!(warmed_key(&world, hud_view(TextureFormat::Rgba8UnormSrgb)), warmed);
}

fn skinned_section() -> Mesh {
    let mesh = SkeletalMesh {
        materials: Vec::new(),
        scale: Vector::new(1.0, 1.0, 1.0),
        origin: Vector::ZERO,
        rot_origin: Rotator::ZERO,
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        influences: vec![Influence { bone: 0, weight: 1.0 }; 3],
        influence_starts: vec![0, 1, 2, 3],
        wedges: (0..3).map(|point| Wedge { point, uv: [0.0; 2] }).collect(),
        indices: vec![0, 1, 2],
        sections: vec![SkelMeshSection { material: 0, first_face: 0, num_faces: 1 }],
        bones: Vec::new(),
        default_animation: 0,
        attach_aliases: Vec::new(),
    };
    p2_bevy_assets::skeletal_mesh_to_meshes(&mesh, true).remove(0).0
}

fn opaque() -> MaterialProperties {
    MaterialProperties { mesh_pipeline_key_bits: ErasedMeshPipelineKey::new(MeshPipelineKey::NONE), ..Default::default() }
}

fn world_with<M: Asset>(mesh: &Mesh, properties: MaterialProperties) -> World {
    let mut meshes = RenderAssets::<RenderMesh>::default();
    let layout = mesh.get_mesh_vertex_buffer_layout(&mut MeshVertexBufferLayouts::default());
    let key_bits = BaseMeshPipelineKey::from_primitive_topology_and_strip_index(mesh.primitive_topology(), None);
    meshes.insert(AssetId::<Mesh>::default(), RenderMesh { vertex_count: 3, aabb_center: Vec3::ZERO, buffer_info: RenderMeshBufferInfo::NonIndexed, key_bits, layout });
    let mut materials = ErasedRenderAssets::<PreparedMaterial>::default();
    materials.insert(AssetId::<M>::default(), PreparedMaterial { binding: Default::default(), properties: Arc::new(properties) });
    let mut world = World::new();
    world.insert_resource(meshes);
    world.insert_resource(materials);
    world
}

#[test]
fn only_a_plain_skinned_section_and_an_opaque_actor_material_are_warmed() {
    let skinned = skinned_section();
    let found = carried_section(&world_with::<ActorLitMaterial>(&skinned, opaque())).expect("a skinned section");
    assert_eq!(found.mesh_key, MeshPipelineKey::from_bits_retain(triangles().bits()));

    let mut colored = skinned.clone();
    colored.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; 3]);
    let mut second_uv = skinned.clone();
    let uvs = second_uv.remove_attribute(Mesh::ATTRIBUTE_UV_0).expect("texture coordinates");
    second_uv.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs);
    let mut lines = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    for (attribute, values) in skinned.attributes() {
        lines.insert_attribute(*attribute, values.clone());
    }
    let rejected = [
        ("standard", world_with::<StandardMaterial>(&skinned, opaque())),
        ("masked", world_with::<ActorLitMaterial>(&skinned, MaterialProperties { alpha_mode: AlphaMode::Mask(0.5), ..opaque() })),
        ("transmissive", world_with::<ActorLitMaterial>(&skinned, MaterialProperties { reads_view_transmission_texture: true, ..opaque() })),
        ("coloured", world_with::<ActorLitMaterial>(&colored, opaque())),
        ("56 bytes without the first UV set", world_with::<ActorLitMaterial>(&second_uv, opaque())),
        ("lines", world_with::<ActorLitMaterial>(&lines, opaque())),
        ("empty", World::new()),
    ];
    for (name, world) in &rejected {
        assert!(carried_section(world).is_none(), "{name}");
    }
}

fn extracted(hud: RetainedViewEntity) -> ExtractedView {
    ExtractedView {
        retained_view_entity: hud,
        clip_from_view: Mat4::IDENTITY,
        world_from_view: GlobalTransform::IDENTITY,
        clip_from_world: None,
        target_format: TextureFormat::Rgba16Float,
        viewport: UVec4::ZERO,
        color_grading: ColorGrading::default(),
        invert_culling: false,
    }
}

#[test]
fn the_warm_up_waits_for_missing_resources_and_drops_its_section_on_reveal() {
    let mut world = world_with::<ActorLitMaterial>(&skinned_section(), opaque());
    let warm = world.register_system(warm_carried_depth);
    let holders = |world: &mut World| {
        world.run_system(warm).expect("the warm-up runs");
        let materials = world.resource::<ErasedRenderAssets<PreparedMaterial>>();
        materials.get(AssetId::<ActorLitMaterial>::default()).map(|material| Arc::strong_count(&material.properties))
    };
    assert_eq!(holders(&mut world), Some(1));
    world.insert_resource(CompilingPipelines::default());
    assert_eq!(holders(&mut world), Some(2));

    let hud = hud_id(Entity::PLACEHOLDER);
    world.spawn((extracted(hud), CarriedViews(Vec::new())));
    holders(&mut world);
    let mut keys = ViewKeyCache::default();
    keys.insert(hud, hud_view(TextureFormat::Rgba16Float));
    world.insert_resource(keys);
    holders(&mut world);
    world.insert_resource(ModernFlags { bits: 0, key: MODERN });
    world.init_resource::<DepthOnlyPipelines>();
    holders(&mut world);
    assert!(world.resource::<DepthOnlyPipelines>().unique.is_empty());

    world.resource::<CompilingPipelines>().set_shown(true);
    assert_eq!(holders(&mut world), Some(1));
}

fn warmed_pair() -> CarriedWarmup {
    let mut world = world_with::<ActorLitMaterial>(&skinned_section(), opaque());
    world.insert_resource(ModernFlags { bits: 0, key: MODERN });
    let look = warmed_look(&world, hud_view(TextureFormat::Rgba16Float));
    CarriedWarmup { section: carried_section(&world), look: Some(look), color: Some(CachedRenderPipelineId::new(7)), shown: false }
}

fn is_empty(warmup: &CarriedWarmup) -> bool {
    warmup.section.is_none() && warmup.look.is_none() && warmup.color.is_none()
}

#[test]
fn the_masked_candidate_is_offered_once_after_the_backlog_drains() {
    let mut warmup = warmed_pair();
    let look = warmup.look;
    for backlog in [14, 1] {
        warmup.follow(true, false);
        assert!(warmup.take_drained(backlog).is_none());
        assert!(!is_empty(&warmup));
    }
    let ((_, offered), color) = warmup.take_drained(0).expect("the warmed pair");
    assert!(Some(offered) == look);
    assert_eq!(color.id(), 7);
    assert!(is_empty(&warmup));
    warmup.follow(true, false);
    assert!(warmup.take_drained(0).is_none());
}

#[test]
fn a_candidate_without_an_opaque_pipeline_is_dropped_at_reveal() {
    let mut warmup = CarriedWarmup { color: None, ..warmed_pair() };
    warmup.follow(true, false);
    assert!(warmup.take_drained(14).is_none());
    assert!(is_empty(&warmup));
}

#[test]
fn a_new_load_or_device_forgets_the_warmed_pair() {
    let mut warmup = warmed_pair();
    for shown in [false, true] {
        warmup.follow(shown, false);
        assert!(!is_empty(&warmup));
    }
    warmup.follow(false, false);
    assert!(is_empty(&warmup));
    for shown in [false, true] {
        let mut warmup = warmed_pair();
        warmup.follow(shown, true);
        assert!(is_empty(&warmup));
    }
}

#[test]
fn a_changed_hud_or_key_no_longer_matches_the_warmed_look() {
    let changes: [(&str, fn(&mut World, RetainedViewEntity)); 5] = [
        ("modern flags", |world, _| world.insert_resource(ModernFlags { bits: 0, key: CLASSIC })),
        ("screen texture", |world, _| world.resource_mut::<ScreenTexture>().image = Some(Handle::default())),
        ("view key", |world, hud| {
            world.resource_mut::<ViewKeyCache>().insert(hud, hud_view(TextureFormat::Rgba8UnormSrgb));
        }),
        ("no view key", |world, hud| {
            world.resource_mut::<ViewKeyCache>().remove(&hud);
        }),
        ("another camera", |world, _| {
            let next = hud_id(world.spawn_empty().id());
            world.resource_mut::<ViewKeyCache>().insert(next, hud_view(TextureFormat::Rgba16Float));
            let mut views = world.query::<&mut ExtractedView>();
            views.single_mut(world).expect("one view").retained_view_entity = next;
        }),
    ];
    for (name, change) in changes {
        let mut world = world_with::<ActorLitMaterial>(&skinned_section(), opaque());
        let section = carried_section(&world).expect("a skinned section");
        let hud = hud_id(Entity::PLACEHOLDER);
        world.spawn((extracted(hud), CarriedViews(Vec::new())));
        let mut keys = ViewKeyCache::default();
        keys.insert(hud, hud_view(TextureFormat::Rgba16Float));
        world.insert_resource(keys);
        world.insert_resource(ModernFlags { bits: 0, key: MODERN });
        world.init_resource::<ScreenTexture>();
        let mut huds = world.query_filtered::<&ExtractedView, With<CarriedViews>>();
        let warmed = carried_look(&world, &mut huds, &section);
        assert!(warmed.is_some());
        assert!(carried_look(&world, &mut huds, &section) == warmed);
        change(&mut world, hud);
        assert!(carried_look(&world, &mut huds, &section) != warmed, "{name}");
    }
}
