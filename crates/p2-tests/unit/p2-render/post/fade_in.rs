use super::*;
use bevy::ecs::system::SystemId;
use bevy::light::NotShadowCaster;
use bevy::mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts};
use bevy::render::MainWorld;
use bevy::render::mesh::RenderMeshBufferInfo;
use p2_assets::FrameBufferBlending;
use p2_host::settings::MODERN_FADE_IN;
use crate::world::mesh_light::DynamicLit;
use crate::world::shader_layers::PassState;

#[test]
fn the_band_ends_the_eyes_offset_past_the_cut() {
    assert_eq!(fade_band(1000.0, 10, 0.0), Some(750.0..1000.0));
    assert_eq!(fade_band(1000.0, 10, 48.0), Some(750.0..1048.0));
    let band = fade_band(1000.0, 4, 0.0).unwrap();
    assert!((band.start - 900.0).abs() < 0.01 && band.end == 1000.0);
}

#[test]
fn a_short_distance_keeps_a_band_wider_than_the_eyes_offset() {
    assert_eq!(fade_band(1000.0, 1, 48.0), Some(808.0..1048.0));
    assert_eq!(fade_band(100.0, 1, 48.0), Some(0.0..148.0));
}

#[test]
fn no_band_without_a_distance_or_a_level() {
    assert_eq!(fade_band(0.0, 5, 48.0), None);
    assert_eq!(fade_band(-500.0, 5, 48.0), None);
    assert_eq!(fade_band(1000.0, 0, 48.0), None);
}

#[test]
fn the_range_never_hides_what_the_game_still_shows() {
    let range = VisibilityRange { start_margin: 0.0..0.0, end_margin: fade_band(1000.0, 5, 48.0).unwrap(), use_aabb: false };
    assert!(!range.is_culled(1047.0) && range.is_culled(1048.0) && !range.is_abrupt());
}

#[test]
fn a_far_eye_fades_nothing() {
    assert_eq!(stepped_eye_offset(40.0), Some(48.0));
    assert_eq!(stepped_eye_offset(96.0), Some(96.0));
    assert_eq!(stepped_eye_offset(97.0), None);
}

#[test]
fn the_draws_are_walked_again_only_when_a_distance_or_a_draw_changes() {
    let actor = p2_handoff::ObjectId::from_index(1);
    let mut facts = FrameFacts { in_play: true, eye_to_view_target: Some(0.0), ..Default::default() };
    facts.cull_distances.insert(actor, 1000.0);
    let mut world = World::new();
    world.insert_resource(facts);
    world.insert_resource(Settings::read(|query| match query {
        p2_host::settings::MODERN_GRAPHICS => "True".to_owned(),
        MODERN_FADE_IN => "10".to_owned(),
        _ => String::new(),
    }));
    let root = world.spawn(ActorModel(actor)).id();
    let draw = world.spawn((Mesh3d::default(), ChildOf(root))).id();
    let fade = world.register_system(fade_by_cull_distance);
    let end = |world: &World, draw: Entity| world.get::<VisibilityRange>(draw).map(|range| range.end_margin.end);
    world.run_system(fade).unwrap();
    assert_eq!(end(&world, draw), Some(1000.0));
    let elsewhere = VisibilityRange { start_margin: 0.0..0.0, end_margin: 0.0..1.0, use_aabb: false };
    world.entity_mut(draw).insert(elsewhere.clone());
    world.run_system(fade).unwrap();
    assert_eq!(end(&world, draw), Some(1.0));
    let late = world.spawn((Mesh3d::default(), ChildOf(root))).id();
    world.run_system(fade).unwrap();
    assert_eq!((end(&world, draw), end(&world, late)), (Some(1000.0), Some(1000.0)));
    let mut facts = world.resource_mut::<FrameFacts>();
    facts.cull_distances.insert(actor, 2000.0);
    facts.cull_version += 1;
    world.entity_mut(draw).insert(elsewhere);
    world.run_system(fade).unwrap();
    assert_eq!((end(&world, draw), end(&world, late)), (Some(2000.0), Some(2000.0)));
}

struct Loading {
    render: World,
    find: SystemId,
    prepare: SystemId,
}

impl Loading {
    fn new() -> Self {
        let mut main = MainWorld::default();
        main.insert_resource(LoadHold(true));
        main.init_resource::<DistantLooks>();
        main.init_resource::<Assets<Mesh>>();
        main.init_resource::<Assets<MeshLitMaterial>>();
        let prepare = main.register_system(prepare_distant_looks);
        let mut render = World::new();
        render.insert_resource(main);
        render.init_resource::<RenderAssets<RenderMesh>>();
        let find = render.register_system(find_distant_looks);
        Self { render, find, prepare }
    }

    fn main(&mut self) -> &mut World {
        self.render.resource_mut::<MainWorld>().into_inner()
    }

    fn frame(&mut self) {
        let prepare = self.prepare;
        self.main().run_system(prepare).unwrap();
        self.render.run_system(self.find).unwrap();
    }

    fn hold(&mut self, holding: bool) {
        self.main().insert_resource(LoadHold(holding));
    }

    fn prop(&mut self, mut mesh: Mesh, material: MeshLitMaterial) -> (Entity, Handle<MeshLitMaterial>) {
        let layout = mesh.get_mesh_vertex_buffer_layout(&mut MeshVertexBufferLayouts::default());
        let key_bits = BaseMeshPipelineKey::from_primitive_topology_and_strip_index(mesh.primitive_topology(), None);
        mesh.take_gpu_data().unwrap();
        let main = self.main();
        let mesh = main.resource_mut::<Assets<Mesh>>().add(mesh);
        let material = main.resource_mut::<Assets<MeshLitMaterial>>().add(material);
        let entity = main.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Faded)).id();
        let prepared = RenderMesh { vertex_count: 1, aabb_center: Vec3::ZERO, buffer_info: RenderMeshBufferInfo::NonIndexed, key_bits, layout };
        self.render.resource_mut::<RenderAssets<RenderMesh>>().insert(&mesh, prepared);
        (entity, material)
    }

    fn proxies(&mut self) -> Vec<Handle<MeshLitMaterial>> {
        let main = self.main();
        let mut proxies = main.query_filtered::<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>, &VisibilityRange), (With<NotShadowCaster>, Without<Faded>)>();
        let meshes = main.resource::<Assets<Mesh>>();
        proxies
            .iter(main)
            .map(|(mesh, material, range)| {
                let mesh = meshes.get(&mesh.0).unwrap();
                assert_eq!(mesh.attributes().map(|(attribute, _)| attribute.id).collect::<Vec<_>>(), PLAIN_LAYOUT.map(|attribute| attribute.id));
                assert_eq!((mesh.count_vertices(), mesh.indices().map(|indices| indices.iter().collect::<Vec<_>>())), (1, Some(vec![0; 3])));
                assert!(!range.is_abrupt() && range.is_visible_at_all(100_000.0));
                material.0.clone()
            })
            .collect()
    }
}

fn plain_mesh() -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]])
}

fn look(alpha_mode: AlphaMode, two_sided: bool) -> MeshLitMaterial {
    let mut base = StandardMaterial { alpha_mode, ..Default::default() };
    if two_sided {
        base.cull_mode = None;
    }
    MeshLitMaterial { base, extension: DynamicLit::default() }
}

#[test]
fn each_plain_look_of_the_distant_props_is_prepared_once() {
    let mut loading = Loading::new();
    let (_, solid) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, false));
    let (_, masked) = loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), true));
    let (_, clear) = loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, false));
    loading.prop(plain_mesh(), MeshLitMaterial { base: StandardMaterial { base_color: Color::BLACK, ..Default::default() }, extension: DynamicLit::default() });
    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.25), true));
    for _ in 0..4 {
        loading.frame();
    }
    let proxies = loading.proxies();
    assert_eq!(proxies.len(), 3);
    assert!([solid, masked, clear].iter().all(|material| proxies.contains(material)));
}

#[test]
fn other_layouts_and_looks_are_left_alone() {
    let mut loading = Loading::new();
    let colored = || plain_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]]);
    loading.prop(colored(), look(AlphaMode::Opaque, false));
    loading.prop(plain_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]]), look(AlphaMode::Opaque, false));
    let additive = PassState { blend: Some(FrameBufferBlending::Translucent), ..Default::default() };
    loading.prop(colored(), MeshLitMaterial { extension: DynamicLit { pass: additive, ..Default::default() }, ..look(AlphaMode::Add, true) });
    loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { pass: additive, ..Default::default() }, ..look(AlphaMode::Premultiplied, false) });
    loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, true));
    loading.prop(plain_mesh(), look(AlphaMode::Opaque, true));
    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), false));
    loading.prop(plain_mesh(), look(AlphaMode::Mask(2.0), true));
    for pass in [PassState { no_depth_test: true, ..Default::default() }, PassState { wire: true, ..Default::default() }] {
        loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { pass, ..Default::default() }, ..look(AlphaMode::Opaque, false) });
    }
    for alpha_mode in [AlphaMode::Add, AlphaMode::Blend, AlphaMode::Multiply] {
        loading.prop(plain_mesh(), look(alpha_mode, false));
    }
    loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { sky: true, ..Default::default() }, ..look(AlphaMode::Opaque, false) });
    let mut staged = look(AlphaMode::Opaque, false);
    staged.extension.layers.stage_count = 1;
    loading.prop(plain_mesh(), staged);
    let (unfaded, _) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, false));
    loading.main().entity_mut(unfaded).remove::<Faded>();
    for _ in 0..3 {
        loading.frame();
    }
    assert!(loading.proxies().is_empty());
}

#[test]
fn distant_looks_follow_late_props_and_leave_nothing_for_the_next_load() {
    let mut loading = Loading::new();
    let (prop, solid) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, false));
    loading.frame();
    loading.frame();
    assert_eq!(loading.proxies(), std::slice::from_ref(&solid));
    let (_, late) = loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, false));
    loading.frame();
    loading.frame();
    assert!(loading.proxies().len() == 2 && loading.proxies().contains(&late));

    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), true));
    loading.frame();
    loading.hold(false);
    for _ in 0..3 {
        loading.frame();
        assert!(loading.proxies().is_empty());
        assert!(loading.main().resource::<DistantLooks>().0.lock().unwrap().is_empty());
    }
    let main = loading.main();
    assert!(main.get::<VisibilityRange>(prop).is_none() && main.get::<MeshMaterial3d<MeshLitMaterial>>(prop).is_some_and(|material| material.0 == solid));

    loading.hold(true);
    loading.frame();
    loading.frame();
    assert_eq!(loading.proxies().len(), 3);
}

#[test]
fn the_fade_runs_without_a_renderer_or_a_load() {
    let mut app = App::new();
    app.init_resource::<FrameFacts>().init_resource::<Settings>().add_plugins(FadeInPlugin);
    app.update();
    app.update();

    let mut main = MainWorld::default();
    main.init_resource::<DistantLooks>();
    let mut render = World::new();
    render.insert_resource(main);
    let find = render.register_system(find_distant_looks);
    render.run_system(find).unwrap();
    render.resource_mut::<MainWorld>().insert_resource(LoadHold(true));
    render.run_system(find).unwrap();
}
