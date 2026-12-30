use super::*;
use bevy::ecs::system::SystemId;
use bevy::light::NotShadowCaster;
use bevy::mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts, VertexAttributeValues};
use bevy::render::MainWorld;
use bevy::render::mesh::RenderMeshBufferInfo;
use bevy::render::render_resource::VertexFormat;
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

fn fading_settings() -> Settings {
    Settings::read(|query| match query {
        p2_host::settings::MODERN_GRAPHICS => "True".to_owned(),
        MODERN_FADE_IN => "10".to_owned(),
        _ => String::new(),
    })
}

#[test]
fn the_draws_are_walked_again_only_when_a_distance_or_a_draw_changes() {
    let actor = p2_handoff::ObjectId::from_index(1);
    let mut facts = FrameFacts { in_play: true, eye_to_view_target: Some(0.0), ..Default::default() };
    facts.cull_distances.insert(actor, 1000.0);
    let mut world = World::new();
    world.insert_resource(facts);
    world.insert_resource(fading_settings());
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
        main.insert_resource(fading_settings());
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

    fn proxies(&mut self) -> Vec<(DistantLayout, Handle<MeshLitMaterial>)> {
        let main = self.main();
        let mut proxies = main.query_filtered::<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>, &VisibilityRange), (With<NotShadowCaster>, Without<Faded>)>();
        let meshes = main.resource::<Assets<Mesh>>();
        proxies
            .iter(main)
            .map(|(mesh, material, range)| {
                let mesh = meshes.get(&mesh.0).unwrap();
                let (layout, stride) = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
                    None => (DistantLayout::Plain, 32),
                    Some(VertexAttributeValues::Float32x4(colors)) if *colors == [[1.0; 4]] => (DistantLayout::Colored, 48),
                    other => panic!("unexpected proxy colours: {other:?}"),
                };
                let mut expected = vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_NORMAL.id, Mesh::ATTRIBUTE_UV_0.id];
                expected.extend((layout == DistantLayout::Colored).then_some(Mesh::ATTRIBUTE_COLOR.id));
                assert_eq!(mesh.attributes().map(|(attribute, _)| attribute.id).collect::<Vec<_>>(), expected);
                assert_eq!((mesh.get_vertex_size(), mesh.primitive_topology()), (stride, PrimitiveTopology::TriangleList));
                assert_eq!((mesh.count_vertices(), mesh.indices().map(|indices| indices.iter().collect::<Vec<_>>())), (1, Some(vec![0; 3])));
                assert!(!range.is_abrupt() && range.is_visible_at_all(100_000.0));
                (layout, material.0.clone())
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

fn colored_mesh() -> Mesh {
    plain_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.5f32; 4]])
}

fn look(alpha_mode: AlphaMode, cull_mode: Option<Face>) -> MeshLitMaterial {
    MeshLitMaterial { base: StandardMaterial { alpha_mode, cull_mode, ..Default::default() }, extension: DynamicLit::default() }
}

#[test]
fn each_plain_look_of_the_distant_props_is_prepared_once() {
    let mut loading = Loading::new();
    let (_, solid) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, Some(Face::Back)));
    let (_, masked) = loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), None));
    let (_, clear) = loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, Some(Face::Back)));
    loading.prop(plain_mesh(), MeshLitMaterial { base: StandardMaterial { base_color: Color::BLACK, ..Default::default() }, extension: DynamicLit::default() });
    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.25), None));
    for _ in 0..4 {
        loading.frame();
    }
    let proxies = loading.proxies();
    assert_eq!(proxies.len(), 3);
    assert!([solid, masked, clear].into_iter().all(|material| proxies.contains(&(DistantLayout::Plain, material))));
}

#[test]
fn one_masked_look_is_prepared_once_for_each_layout_in_every_load() {
    let mut loading = Loading::new();
    let cutout = |cutoff| look(AlphaMode::Mask(cutoff), None);
    let (_, plain) = loading.prop(plain_mesh(), cutout(0.5));
    let (prop, colored) = loading.prop(colored_mesh(), cutout(0.5));
    loading.prop(plain_mesh(), cutout(0.25));
    loading.prop(colored_mesh(), cutout(0.25));
    let same_material = MeshMaterial3d(colored.clone());
    let mesh = loading.main().get::<Mesh3d>(prop).unwrap().clone();
    loading.main().spawn((mesh, same_material, Faded));
    for _ in 0..2 {
        loading.main().insert_resource(LoadHold(true));
        for _ in 0..4 {
            loading.frame();
        }
        let proxies = loading.proxies();
        assert_eq!(proxies.len(), 2);
        assert!(proxies.contains(&(DistantLayout::Plain, plain.clone())) && proxies.contains(&(DistantLayout::Colored, colored.clone())));
        loading.main().insert_resource(LoadHold(false));
        loading.frame();
        assert!(loading.proxies().is_empty());
    }
    assert!(loading.main().get::<VisibilityRange>(prop).is_none());
}

#[test]
fn only_the_two_sided_cutout_is_prepared_with_vertex_colors() {
    let mut loading = Loading::new();
    let cutout = || look(AlphaMode::Mask(0.5), None);
    for alpha_mode in [AlphaMode::Opaque, AlphaMode::Premultiplied, AlphaMode::Blend, AlphaMode::Add, AlphaMode::Multiply, AlphaMode::Mask(2.0)] {
        for cull_mode in [None, Some(Face::Back)] {
            loading.prop(colored_mesh(), look(alpha_mode, cull_mode));
        }
    }
    for cull_mode in [Face::Back, Face::Front] {
        loading.prop(colored_mesh(), look(AlphaMode::Mask(0.5), Some(cull_mode)));
    }
    let passes = [
        PassState { blend: Some(FrameBufferBlending::Translucent), ..Default::default() },
        PassState { no_depth_test: true, ..Default::default() },
        PassState { wire: true, ..Default::default() },
    ];
    for pass in passes {
        loading.prop(colored_mesh(), MeshLitMaterial { extension: DynamicLit { pass, ..Default::default() }, ..cutout() });
    }
    loading.prop(colored_mesh(), MeshLitMaterial { extension: DynamicLit { sky: true, ..Default::default() }, ..cutout() });
    let mut staged = cutout();
    staged.extension.layers.stage_count = 1;
    loading.prop(colored_mesh(), staged);

    let tangents = plain_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0f32; 4]]);
    assert_eq!(tangents.get_vertex_size(), colored_mesh().get_vertex_size());
    let color_id = MeshVertexAttribute { format: VertexFormat::Uint32x4, ..Mesh::ATTRIBUTE_COLOR };
    let integers = plain_mesh().with_inserted_attribute(color_id, VertexAttributeValues::Uint32x4(vec![[1; 4]]));
    assert_eq!(integers.get_vertex_size(), colored_mesh().get_vertex_size());
    let mut lines = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::RENDER_WORLD);
    for (attribute, values) in colored_mesh().attributes() {
        lines.insert_attribute(*attribute, values.clone());
    }
    let second_uvs = colored_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]]);
    for mesh in [tangents, integers, lines, second_uvs, colored_mesh().with_removed_attribute(Mesh::ATTRIBUTE_NORMAL)] {
        loading.prop(mesh, cutout());
    }
    for _ in 0..3 {
        loading.frame();
    }
    assert!(loading.proxies().is_empty());
}

#[test]
fn other_layouts_and_looks_are_left_alone() {
    let mut loading = Loading::new();
    loading.prop(colored_mesh(), look(AlphaMode::Opaque, Some(Face::Back)));
    loading.prop(plain_mesh().with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]]), look(AlphaMode::Opaque, Some(Face::Back)));
    let additive = PassState { blend: Some(FrameBufferBlending::Translucent), ..Default::default() };
    loading.prop(colored_mesh(), MeshLitMaterial { extension: DynamicLit { pass: additive, ..Default::default() }, ..look(AlphaMode::Add, None) });
    loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { pass: additive, ..Default::default() }, ..look(AlphaMode::Premultiplied, Some(Face::Back)) });
    loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, None));
    loading.prop(plain_mesh(), look(AlphaMode::Opaque, None));
    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), Some(Face::Back)));
    loading.prop(plain_mesh(), look(AlphaMode::Mask(2.0), None));
    for pass in [PassState { no_depth_test: true, ..Default::default() }, PassState { wire: true, ..Default::default() }] {
        loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { pass, ..Default::default() }, ..look(AlphaMode::Opaque, Some(Face::Back)) });
    }
    for alpha_mode in [AlphaMode::Add, AlphaMode::Blend, AlphaMode::Multiply] {
        loading.prop(plain_mesh(), look(alpha_mode, Some(Face::Back)));
    }
    loading.prop(plain_mesh(), MeshLitMaterial { extension: DynamicLit { sky: true, ..Default::default() }, ..look(AlphaMode::Opaque, Some(Face::Back)) });
    let mut staged = look(AlphaMode::Opaque, Some(Face::Back));
    staged.extension.layers.stage_count = 1;
    loading.prop(plain_mesh(), staged);
    let (unfaded, _) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, Some(Face::Back)));
    loading.main().entity_mut(unfaded).remove::<Faded>();
    for _ in 0..3 {
        loading.frame();
    }
    assert!(loading.proxies().is_empty());
}

#[test]
fn distant_looks_follow_late_props_and_leave_nothing_for_the_next_load() {
    let mut loading = Loading::new();
    let (prop, solid) = loading.prop(plain_mesh(), look(AlphaMode::Opaque, Some(Face::Back)));
    loading.frame();
    loading.frame();
    assert_eq!(loading.proxies(), [(DistantLayout::Plain, solid.clone())]);
    let (_, late) = loading.prop(plain_mesh(), look(AlphaMode::Premultiplied, Some(Face::Back)));
    loading.frame();
    loading.frame();
    assert!(loading.proxies().len() == 2 && loading.proxies().contains(&(DistantLayout::Plain, late)));

    loading.prop(plain_mesh(), look(AlphaMode::Mask(0.5), None));
    loading.frame();
    loading.main().insert_resource(LoadHold(false));
    for _ in 0..3 {
        loading.frame();
        assert!(loading.proxies().is_empty());
        assert!(loading.main().resource::<DistantLooks>().0.lock().unwrap().is_empty());
    }
    let main = loading.main();
    assert!(main.get::<VisibilityRange>(prop).is_none() && main.get::<MeshMaterial3d<MeshLitMaterial>>(prop).is_some_and(|material| material.0 == solid));

    loading.main().insert_resource(LoadHold(true));
    loading.frame();
    loading.frame();
    assert_eq!(loading.proxies().len(), 3);
}

#[test]
fn switching_to_classic_drops_both_prepared_and_pending_distant_looks() {
    let mut loading = Loading::new();
    loading.prop(plain_mesh(), look(AlphaMode::Opaque, Some(Face::Back)));
    loading.frame();
    loading.prop(colored_mesh(), look(AlphaMode::Mask(0.5), None));
    loading.frame();
    assert_eq!(loading.proxies().len(), 1);
    assert_eq!(loading.main().resource::<DistantLooks>().0.lock().unwrap().len(), 1);

    loading.main().insert_resource(Settings::default());
    for _ in 0..2 {
        loading.frame();
        assert!(loading.proxies().is_empty());
        assert!(loading.main().resource::<DistantLooks>().0.lock().unwrap().is_empty());
    }
    loading.main().insert_resource(fading_settings());
    loading.frame();
    loading.frame();
    assert_eq!(loading.proxies().len(), 2);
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
