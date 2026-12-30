use super::*;
use bevy::mesh::{Indices, Mesh3d, PrimitiveTopology};
use p2_unreal::{Value, classes::Actor};

#[path = "spawned/canvas_pending.rs"]
mod canvas_pending;

#[path = "spawned/pending.rs"]
mod pending;

const COATING: &str = "Paint.Blue";
const TEXTURE: &str = "Texture";
const PANEL: &str = "Props.Panel";

fn mesh_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId) {
    use p2_test_package::{PackageBuilder, PropertyType};

    let package = "MeshChange";
    let mut p = PackageBuilder::new(package);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, PropertyType::Float, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, STATIC_MESH_CLASS, PropertyType::Object, 0);
    p.property(actor, "DrawType", PropertyType::Byte, 0);
    p.property(actor, "bUnlit", PropertyType::Bool, 0);
    p.property(actor, "bCollideActors", PropertyType::Bool, 0);
    let lod = p.struct_type("LodSM");
    p.property(lod, "Distance", PropertyType::Float, 0);
    p.property(lod, STATIC_MESH_CLASS, PropertyType::Object, 0);
    p.array_property(actor, "StaticMeshLOD", PropertyType::Struct(lod), 0);
    p.property(actor, "DrawScale", PropertyType::Float, 0);
    p.property(actor, "DrawScale3D", PropertyType::Struct(vector), 0);
    p.array_property(actor, "Skins", PropertyType::Object, 0);
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class(package, "Actor").unwrap();
    let actor = vm.new_object(class, None);
    let skin = vm.stub(COATING, TEXTURE);
    assert!(vm.store.set(actor, Actor::DrawType, Value::Byte(p2_assets::EDrawType::StaticMesh as u8)));
    assert!(vm.store.set(actor, Actor::DrawScale, Value::Float(1.0)));
    assert!(vm.store.set(actor, Actor::DrawScale3D, Value::Vector([-1.0, 1.0, 1.0].into())));
    assert!(vm.store.set(actor, Actor::Skins, Value::Array(vec![Value::Object(None), Value::Object(Some(skin))])));
    (vm, actor)
}

fn triangle(meshes: &mut Assets<Mesh>) -> (Handle<Mesh>, Arc<StaticMesh>) {
    let mut base = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::all());
    base.insert_indices(Indices::U16(vec![0, 1, 2]));
    let original = meshes.add(base);
    let source = Arc::new(StaticMesh { positions: vec![[0.0; 3]; 3], ..StaticMesh::default() });
    (original, source)
}

fn indices(meshes: &Assets<Mesh>, handle: &Handle<Mesh>) -> Vec<usize> {
    meshes.get(handle).unwrap().indices().unwrap().iter().collect()
}

#[test]
fn mesh_flags_lods_and_sparse_skins_follow_only_the_edited_actor() {
    let (mut vm, actor) = mesh_fixture("panel-lods");
    let class = vm.store.object(actor).class.unwrap();
    let peer = vm.new_object(class, None);
    let [near, far] = ["Props.Near", "Props.Far"];
    let [mesh, first, last] = [PANEL, near, far].map(|path| vm.stub(path, STATIC_MESH_CLASS));
    let original = vm.store.get(actor, Actor::Skins).unwrap();
    for field in [Actor::DrawType.erase(), Actor::DrawScale.erase(), Actor::DrawScale3D.erase()] {
        let value = vm.store.get(actor, field).unwrap();
        assert!(vm.store.set(peer, field, value));
    }
    assert!(vm.store.set(peer, Actor::Skins, original.clone()));
    for id in [actor, peer] {
        assert!(vm.store.set(id, Actor::StaticMesh, Value::Object(Some(mesh))));
    }
    let baseline = crate::actors::actor_look(&vm, peer);
    let set = "SetLodStaticMesh";
    for (distance, level) in [(1000.0, first), (500.0, first), (1000.0, last)] {
        let before = crate::actors::actor_look(&vm, actor);
        vm.call_native(set, Some(actor), &mut [Value::Float(distance), Value::Object(Some(level))]).unwrap();
        assert_ne!(before, crate::actors::actor_look(&vm, actor));
    }
    let paint = "Paint.Red";
    let red = vm.stub(paint, TEXTURE);
    let mut meshes = Assets::<Mesh>::default();
    let (handle, source) = triangle(&mut meshes);
    let sections = [SectionView::textured(handle.clone(), None), SectionView::textured(handle.clone(), None)];
    for (values, slots) in [
        (original, vec![None, Some(COATING)]),
        (Value::Array(vec![Value::Object(Some(red))]), vec![Some(paint)]),
        (Value::Array(Vec::new()), vec![]),
    ] {
        assert!(vm.store.set(actor, Actor::Skins, values));
        let skins: Vec<_> = slots.into_iter().map(|slot| slot.map(|path| SkinMaterial::Path(path.to_owned()))).collect();
        let look = crate::actors::actor_look(&vm, actor);
        for enabled in [true, false, true] {
            vm.call_native("SetCollision", Some(actor), &mut [Value::Bool(enabled)]).unwrap();
            assert_eq!(vm.store.get(actor, Actor::bCollideActors), Some(Value::Bool(enabled)));
            assert_eq!(crate::actors::actor_look(&vm, actor), look);
            assert!(!vm.filtered_from_view(actor, None, p2_unreal::ViewScene::Main, &[]));
            let models = SpawnedActor::new(actor, mesh_actor(&vm, actor), None);
            assert_eq!(models.len(), 3);
            for (distance, path) in [(None, PANEL), (Some(499.0), PANEL), (Some(500.0), near), (Some(1000.0), far), (Some(999.0), near), (Some(0.0), PANEL)] {
                let mut visible = models.iter().filter(|model| model.lod.as_ref().unwrap().drawn_at(distance));
                let model = visible.next().unwrap();
                assert!(visible.next().is_none());
                assert_eq!(model.key, static_model_key(path, &skins));
                let SpawnedDraw::Static(a) = &model.draw else { panic!() };
                assert_eq!(a.scale, [-1.0, 1.0, 1.0].into());
                let (drawn, _) = static_actor_sections(&mut meshes, &source, &sections, a.follow(), a.lighting.unlit);
                assert_eq!(drawn.len(), 2);
                assert!(drawn.iter().all(|section| indices(&meshes, &section.mesh) == [0, 2, 1]));
            }
        }
        assert_eq!(crate::actors::actor_look(&vm, peer), baseline);
        assert_eq!(mesh_actor(&vm, peer).unwrap().skins, [None, Some(SkinMaterial::Path(COATING.to_owned()))]);
        assert_eq!(indices(&meshes, &handle), [0, 1, 2]);
    }
    vm.call_native("ClearLodStaticMesh", Some(actor), &mut []).unwrap();
    let models = SpawnedActor::new(actor, mesh_actor(&vm, actor), None);
    assert_eq!(models.len(), 1);
    assert!(models[0].lod.is_none());
}

#[test]
fn mesh_flags_multiple_draw_type_changes_only_queue_the_final_model() {
    let (mut vm, actor) = mesh_fixture("panel-draw-type");
    let [a, b] = [PANEL, "Props.Replacement"].map(|name| vm.stub(name, STATIC_MESH_CLASS));
    let draw = p2_assets::EDrawType::StaticMesh as u8;
    let mut reports = Vec::new();
    let mut look = crate::actors::actor_look(&vm, actor);
    for (kind, mesh) in [(draw, a), (0, a), (draw, b), (0, b), (draw, a)] {
        assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
        vm.call_native("SetDrawType", Some(actor), &mut [Value::Byte(kind)]).unwrap();
        let next = crate::actors::actor_look(&vm, actor);
        assert_ne!(look, next);
        look = next;
        let mesh = mesh_actor(&vm, actor);
        assert_eq!(mesh.is_some(), kind == draw);
        reports.push(crate::play::Spawned { actor, mesh, skeletal: None, emitter: None, sprite: None, corona: None, restyled: !reports.is_empty() });
    }
    let peer = vm.new_object(vm.store.object(actor).class.unwrap(), None);
    let mut pending = SpawnedActors::default();
    for id in [actor, peer] {
        let mut model = reports[2].mesh.clone().unwrap();
        model.object = id;
        pending.spawn_waiting.extend(SpawnedActor::new(id, Some(model), None));
    }
    let restyled = latest_actor_looks(&mut reports);
    pending.retire_models(&restyled);
    assert_eq!(restyled, FxHashSet::from_iter([actor]));
    assert_eq!(pending.spawn_waiting.len(), 1);
    assert_eq!(pending.spawn_waiting[0].actor, peer);
    let models: Vec<_> = reports.into_iter().flat_map(|report| SpawnedActor::new(actor, report.mesh, report.skeletal)).collect();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].key, static_model_key(PANEL, &[None, Some(SkinMaterial::Path(COATING.to_owned()))]));
}

#[test]
fn live_mesh_scale_updates_existing_lit_and_unlit_sections_without_touching_shared_indices() {
    use crate::play::StaticSections;
    use p2_render::lighting::actor_light::Shading;
    let (mut vm, actor) = mesh_fixture("live-scale");
    let mesh = vm.stub("Prop", STATIC_MESH_CLASS);
    assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
    let (uniform, axes) = ("SetDrawScale", "SetDrawScale3D");
    let mut world = bevy::ecs::world::World::new();
    let mut meshes = Assets::<Mesh>::default();
    let (original, source) = triangle(&mut meshes);
    let sections = [SectionView::textured(original.clone(), None)];
    world.insert_resource(meshes);
    let mut state = bevy::ecs::system::SystemState::<StaticSections>::new(&mut world);
    for unlit in [true, false] {
        assert!(vm.store.set(actor, Actor::bUnlit, Value::Bool(unlit)));
        assert!(vm.store.set(actor, Actor::DrawScale3D, Value::Vector([1.0; 3].into())));
        let a = mesh_actor(&vm, actor).unwrap();
        let (drawn, lit) = static_actor_sections(&mut world.resource_mut::<Assets<Mesh>>(), &source, &sections, a.follow(), a.lighting.unlit);
        assert_eq!(lit.is_none(), unlit);
        let mut section = world.spawn(Mesh3d(drawn[0].mesh.clone()));
        if let Some(lit) = lit {
            section.insert(lit);
        }
        let entity = section.id();
        let mut follow = FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: None };
        let mut was_mirrored = false;
        for (setter, arg, mirrored) in [
            (uniform, Value::Float(2.0), false),
            (axes, Value::Vector([-1.0, 1.0, 1.0].into()), true),
            (axes, Value::Vector([-1.0, -1.0, 1.0].into()), false),
            (uniform, Value::Float(-1.0), true),
            (axes, Value::Vector([1.0; 3].into()), true),
            (uniform, Value::Float(1.0), false),
        ] {
            vm.call_native(setter, Some(actor), &mut [arg]).unwrap();
            let old = world.get::<Mesh3d>(entity).unwrap().0.id();
            let previous = follow.scale;
            follow.scale = crate::actors::actor_scale(&vm, actor);
            state.get_mut(&mut world).unwrap().resize(entity, previous, &follow);
            let current = &world.get::<Mesh3d>(entity).unwrap().0;
            assert_eq!(old != current.id(), mirrored != was_mirrored);
            was_mirrored = mirrored;
            let meshes = world.resource::<Assets<Mesh>>();
            assert_eq!(indices(meshes, current), if mirrored { [0, 2, 1] } else { [0, 1, 2] });
            assert_eq!(indices(meshes, &original), [0, 1, 2]);
            if !unlit {
                let Shading::Vertices { scale, .. } = &world.get::<ActorLit>(entity).unwrap().shading else { panic!() };
                assert_eq!(*scale, follow.scale);
            }
        }
    }
}

#[test]
fn stationary_mesh_swap_keeps_skin_slots_and_mirrors_only_the_actor_copy() {
    let (mut vm, actor) = mesh_fixture("mesh-change");
    let mut meshes = Assets::<Mesh>::default();
    let (original, source) = triangle(&mut meshes);
    let mut look = crate::actors::actor_look(&vm, actor);
    let setter = "SetStaticMesh";
    let report = |mesh, restyled| crate::play::Spawned { actor, mesh, skeletal: None, emitter: None, sprite: None, corona: None, restyled };
    let mut reports = Vec::new();
    for (path, count) in [("Props.A", 2), ("Props.B", 1)] {
        let mesh = vm.stub(path, STATIC_MESH_CLASS);
        vm.call_native(setter, Some(actor), &mut [Value::Object(Some(mesh))]).unwrap();
        let next = crate::actors::actor_look(&vm, actor);
        assert_ne!(look, next);
        look = next;
        let mut a = mesh_actor(&vm, actor).unwrap();
        reports.push(report(Some(a.clone()), !reports.is_empty()));
        assert_eq!(a.static_mesh, path);
        assert_eq!(a.skins, [None, Some(SkinMaterial::Path(COATING.to_owned()))]);
        let sections: Vec<_> = (0..count).map(|i| {
            let mut section = SectionView::textured(original.clone(), None);
            section.tint[0] = i as f32;
            section
        }).collect();
        for unlit in [true, false] {
            a.lighting.unlit = unlit;
            let (drawn, lit) = static_actor_sections(&mut meshes, &source, &sections, a.follow(), a.lighting.unlit);
            assert_eq!(lit.is_none(), unlit);
            assert_eq!(drawn.len(), count);
            for (i, section) in drawn.iter().enumerate() {
                assert_eq!(section.tint[0].to_bits(), (i as f32).to_bits());
                assert_eq!(indices(&meshes, &section.mesh), [0, 2, 1]);
            }
            assert_eq!(indices(&meshes, &original), [0, 1, 2]);
            a.scale.x = 1.0;
            let (ordinary, _) = static_actor_sections(&mut meshes, &source, &sections, a.follow(), a.lighting.unlit);
            assert_eq!(indices(&meshes, &ordinary[0].mesh), [0, 1, 2]);
            a.scale.x = -1.0;
        }
    }
    assert!(latest_actor_looks(&mut reports).contains(&actor));
    assert!(reports[0].mesh.is_none() && reports[1].mesh.is_some());
    vm.call_native(setter, Some(actor), &mut [Value::Object(None)]).unwrap();
    assert_ne!(look, crate::actors::actor_look(&vm, actor));
    assert!(mesh_actor(&vm, actor).is_none());
    reports.push(report(mesh_actor(&vm, actor), true));
    assert!(latest_actor_looks(&mut reports).contains(&actor));
    assert!(reports.iter().all(|event| event.mesh.is_none()));
}

#[test]
fn a_lit_static_starts_with_white_vertices_on_its_own_copy_and_keeps_saved_alpha() {
    use bevy::mesh::VertexAttributeValues::Float32x4;

    let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let alphas = [51, 153, 255];
    let source = Arc::new(StaticMesh { positions: corners.to_vec(), alphas: alphas.map(|alpha| [255, 255, 255, alpha]).to_vec(), ..StaticMesh::default() });
    let opaque = Float32x4(vec![[1.0; 4]; corners.len()]);
    let fading = Float32x4(alphas.map(|alpha| [1.0, 1.0, 1.0, f32::from(alpha) / 255.0]).to_vec());

    let mut meshes = Assets::<Mesh>::default();
    let (plain, _) = triangle(&mut meshes);
    meshes.get_mut(&plain).unwrap().insert_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec());
    let mut colored = meshes.get(&plain).unwrap().clone();
    colored.insert_attribute(Mesh::ATTRIBUTE_COLOR, fading.clone());
    let sections = [plain, meshes.add(colored)].map(|mesh| SectionView::textured(mesh, None));
    let saved = [None, Some(fading.clone())];
    let white = [Some(opaque), Some(fading)];
    let colors = |meshes: &Assets<Mesh>, section: &SectionView| meshes.get(&section.mesh).unwrap().attribute(Mesh::ATTRIBUTE_COLOR).cloned();

    for (unlit, mirrored) in [(true, false), (true, true), (false, false), (false, true)] {
        let scale = p2_math::Vector::new(if mirrored { -1.0 } else { 1.0 }, 1.0, 1.0);
        let follow = FollowActor { actor: ObjectId::from_index(1), scale, pre_pivot: p2_math::Vector::ZERO, skeletal: None };
        let (drawn, lit) = static_actor_sections(&mut meshes, &source, &sections, follow, unlit);
        assert_eq!(lit.is_none(), unlit);
        assert_eq!(drawn.len(), sections.len());
        let expected = if unlit { &saved } else { &white };
        for (index, (section, original)) in drawn.iter().zip(&sections).enumerate() {
            let case = format!("section {index}, unlit {unlit}, mirrored {mirrored}");
            assert_eq!(section.mesh == original.mesh, unlit && !mirrored, "{case}");
            assert_eq!(colors(&meshes, section), expected[index], "{case}");
            assert_eq!(indices(&meshes, &section.mesh), if mirrored { [0, 2, 1] } else { [0, 1, 2] }, "{case}");
            assert_eq!(colors(&meshes, original), saved[index], "{case}");
            assert_eq!(indices(&meshes, &original.mesh), [0, 1, 2], "{case}");
        }
    }
}

#[test]
fn a_section_takes_projectors_only_while_its_actor_is_attached() {
    let (attached, other) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let list: FxHashSet<ObjectId> = [attached].into_iter().collect();
    let follow = |actor, skeletal| FollowActor { actor, scale: p2_math::Vector::new(1.0, 1.0, 1.0), pre_pivot: p2_math::Vector::ZERO, skeletal };
    let skinned = follow(attached, Some((p2_math::Vector::new(1.0, 1.0, 1.0), p2_math::Vector::ZERO, p2_math::Rotator::default())));
    let none = FxHashSet::default();
    assert_eq!(projector_mesh_tag((Some(&skinned), None), &list, &none), decal_tag::ATTACHED);
    assert_eq!(projector_mesh_tag((Some(&follow(attached, None)), None), &list, &none), decal_tag::ATTACHED | decal_tag::STATIC_MESH);
    assert_eq!(projector_mesh_tag((Some(&follow(attached, None)), None), &list, &list), decal_tag::ATTACHED | decal_tag::STATIC_MESH | decal_tag::MOVER);
    assert_eq!(projector_mesh_tag((Some(&follow(other, None)), None), &list, &list), decal_tag::NO_PROJECTORS);
    assert_eq!(projector_mesh_tag((None, None), &list, &none), decal_tag::NO_PROJECTORS);
}

#[test]
fn every_piece_of_a_projection_shares_its_picture_and_uv_rows_but_not_its_gradient() {
    let mut images = Assets::<Image>::default();
    let [image, uv, near, far] = std::array::from_fn(|_| images.add(Image::default()));
    let tag = decal_tag::PROJECTOR | decal_tag::ON_MOVER | 0xf << decal_tag::TARGETS_SHIFT;
    assert_ne!(bsp_only(tag), tag);
    for uv in [Some(uv), None] {
        let mut cache = FxHashMap::default();
        cache.insert(TEXTURE.to_owned(), Some(ProjectorImage { image: image.clone(), size: Vec2::ONE, final_blend: None, uv: uv.clone() }));
        for (gradient, tag) in [(Some(near.clone()), tag), (Some(far.clone()), bsp_only(tag)), (None, tag)] {
            let found = cached_projector_image(&mut cache, None, |_| unreachable!(), TEXTURE).unwrap();
            let decal = projector_decal(&found, gradient.clone(), tag);
            assert_eq!((decal.base_color_texture, decal.metallic_roughness_texture), (Some(image.clone()), uv.clone()));
            assert_eq!((decal.emissive_texture, decal.normal_map_texture, decal.tag), (gradient, None, tag));
        }
    }
}

#[test]
fn a_decal_moves_and_turns_with_its_mover() {
    let mover = ObjectId::from_index(1);
    let decal = Transform::from_xyz(12.0, 1.0, 0.0).with_scale(Vec3::new(4.0, 4.0, 2.0));
    let on_mover = MoverDecal::new(mover, Transform::from_xyz(10.0, 0.0, 0.0), decal);
    let turned = Transform::from_xyz(10.0, 5.0, 0.0).with_rotation(bevy::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
    let placed = on_mover.place(turned);
    assert!(placed.translation.abs_diff_eq(Vec3::new(10.0, 6.0, -2.0), 1e-4));
    assert!(placed.rotation.abs_diff_eq(turned.rotation, 1e-4));
    assert!(placed.scale.abs_diff_eq(decal.scale, 1e-4));
    assert!(on_mover.place(Transform::from_xyz(10.0, 0.0, 0.0)).translation.abs_diff_eq(decal.translation, 1e-4));
}

const DECAL_MOVER: ObjectId = ObjectId(1);
const DECAL_PROJECTOR: ObjectId = ObjectId(2);

fn cast_on_mover(world: &mut bevy::ecs::world::World, mover: crate::play::ActorSnapshot) -> Entity {
    let mut play = PlayWorld::with_actors([(DECAL_MOVER, mover)]);
    play.watch(DECAL_PROJECTOR);
    world.resource_mut::<Play>().set(Some(play));
    let decal = world.spawn_empty().id();
    let mut projectors = world.resource_mut::<Projectors>();
    projectors.dynamic_decals.insert(DECAL_PROJECTOR, decal);
    projectors.mover_decals.insert(DECAL_PROJECTOR, MoverDecal::new(DECAL_MOVER, Transform::IDENTITY, Transform::IDENTITY));
    decal
}

fn decal_state(world: &bevy::ecs::world::World, decal: Entity) -> [bool; 4] {
    let projectors = world.resource::<Projectors>();
    [
        world.get_entity(decal).is_ok(),
        projectors.dynamic_decals.get(&DECAL_PROJECTOR) == Some(&decal),
        projectors.mover_decals.contains_key(&DECAL_PROJECTOR),
        world.resource::<Play>().world().unwrap().watched().any(|actor| actor == DECAL_PROJECTOR),
    ]
}

#[test]
fn a_mover_keeps_its_decal_until_its_first_snapshot_after_a_failed_travel() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = load::tests::host();
    let world = app.world_mut();
    let decal = cast_on_mover(world, crate::play::ActorSnapshot::kept_at([0.0; 3], None));
    world.run_system_once(present_projections).unwrap();
    assert_eq!(decal_state(world, decal), [true; 4]);

    world
        .run_system_once(|session: Res<Session>, mut t: SceneTargets| {
            let left = LeftLevel::leave(&mut t.play).unwrap();
            let source = std::io::ErrorKind::PermissionDenied.into();
            let error = LoadError::Resolve(p2_package::ResolveError::Io { path: "Broken.utx".into(), source });
            session.take_back(Box::new(left), &error, &mut t);
        })
        .unwrap();
    assert!(world.resource::<Play>().world().unwrap().actor(DECAL_MOVER).is_none());
    world.run_system_once(present_projections).unwrap();
    assert_eq!(decal_state(world, decal), [true; 4], "wait for the mover snapshot before removing the decal");
}

#[test]
fn a_destroyed_mover_takes_its_decal_with_it() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = load::tests::host();
    let world = app.world_mut();
    let mut destroyed = crate::play::ActorSnapshot::kept_at([0.0; 3], None);
    destroyed.gone = true;
    let decal = cast_on_mover(world, destroyed);
    assert_eq!(decal_state(world, decal), [true; 4]);
    world.run_system_once(present_projections).unwrap();
    assert_eq!(decal_state(world, decal), [false; 4]);
}

#[test]
fn travel_retires_pending_sections_before_reusing_an_actor_and_mesh_key() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = load::tests::host();
    let world = app.world_mut();
    let (mut vm, actor) = mesh_fixture("scene-replacement");
    let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let mut previous = None;
    for path in [PANEL, "Props.OtherPanel", PANEL] {
        let mesh = vm.stub(path, STATIC_MESH_CLASS);
        assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
        let model = mesh_actor(&vm, actor).unwrap();
        let key = static_model_key(path, &model.skins);
        let (handle, mesh) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
        assert_ne!(previous.as_ref(), Some(&handle));
        let section = SectionView::textured(handle.clone(), None);
        let mut spawned = world.resource_mut::<SpawnedActors>();
        assert_eq!(spawned.pending(), 0);
        assert!(spawned.spawn_models.is_empty());
        spawned.spawn_models.insert(key.clone(), Some(SpawnModel::Static { mesh, sections: vec![section] }));
        let Some(SpawnModel::Static { sections, .. }) = &spawned.spawn_models[&key] else { panic!() };
        assert_eq!(sections[0].mesh, handle);
        previous = Some(handle);
        spawned.spawn_waiting.extend(SpawnedActor::new(actor, Some(model), None));
        spawned.spawn_builds.insert(key, ModelBuild { task: pool.spawn(std::future::pending()) });
        assert_eq!(spawned.pending(), 2);
        assert!(spawned.building());
        world.resource_mut::<Session>().pending = Some(PendingLoad {
            package: map_package(path),
            music_from: Default::default(),
            progress: Arc::default(),
            task: std::thread::spawn(|| Err(LoadFailed { error: LoadError::Panicked { package: PANEL.into() }, left: None })),
        });
        world.run_system_once(|mut session: ResMut<Session>, mut targets: SceneTargets| session.clear(&mut targets)).unwrap();
        assert!(world.resource::<Session>().loading().is_none());
        assert!(!world.resource::<SpawnedActors>().building());
    }
}

fn wait_for_builds(world: &bevy::ecs::world::World) {
    let start = std::time::Instant::now();
    while world.resource::<SpawnedActors>().building() {
        assert!(start.elapsed().as_secs() < 10, "background build did not finish");
        std::thread::yield_now();
    }
}

fn switch_package(name: &str) -> p2_test_package::PackageBuilder {
    use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

    let (format, material) = ("Format", "Material");
    let mut p = PackageBuilder::new(name);
    let [texture, switch] = [TEXTURE, "MaterialSwitch"].map(|class| p.class(class, None));
    p.property(texture, format, PropertyType::Byte, 0);
    p.property(switch, material, PropertyType::Object, 0);
    let [day, _] = [("Day", 10), ("Night", 20)].map(|(name, value)| {
        let picture = p.texture(texture, name, vec![([2, 1], vec![value; 8])]);
        p.default_value(picture, format, DefaultValue::Byte(5));
        picture
    });
    let choice = p.object(switch, "Choice");
    p.default_value(choice, material, DefaultValue::Object(day));
    p
}

#[test]
fn a_first_frame_replacement_hides_only_its_own_placement_even_after_travel() {
    use p2_render::world::scene::{ModelView, Scene, SceneChange, SectionSource, SectionView};

    let mut app = load::tests::host();
    app.init_resource::<p2_render::effects::wounds::WoundSplats>().add_plugins(MapPresentPlugin);
    let [a, b] = [3, 5].map(ObjectId::from_index);
    for (hidden, left) in [(a, 2), (b, 1)] {
        let (mesh, _) = triangle(&mut app.world_mut().resource_mut::<Assets<Mesh>>());
        let models = [(a, 1.0), (b, 2.0)].map(|(actor, x)| {
            let section = SectionView { source: SectionSource::Fixed(actor), ..SectionView::textured(mesh.clone(), None) };
            ModelView { sections: vec![section], instances: vec![Transform::from_xyz(x, 0.0, 0.0)], zone: None, casts: true }
        });
        let scene = Scene {
            models: models.into(),
            placements: Default::default(),
            center: Vec3::ZERO,
            sky: None,
            start: None,
            collision: None,
            fogs: Vec::new(),
            actors: Vec::new(),
            attachments: Vec::new(),
            lighting: None,
            light_bakes: None,
            antiportals: Vec::new(),
            light_maps: Vec::new(),
            shadow_surfaces: Default::default(),
            child_scenes: Vec::new(),
        };
        app.world_mut().write_message(SceneChange::Show(Box::new(scene)));
        let mut play = PlayWorld::with_actors([]);
        play.hide_placement(hidden);
        app.world_mut().resource_mut::<Play>().set(Some(play));
        app.update();
        let world = app.world_mut();
        let seen: Vec<_> = world.query::<(&Mesh3d, &Transform)>().iter(world).filter(|(draw, _)| draw.0 == mesh).map(|(_, t)| t.translation.x as i32).collect();
        assert_eq!(seen, [left]);
    }
}

#[test]
fn a_model_taken_in_after_its_switch_changed_shows_the_present_choice() {
    use bevy::ecs::system::RunSystemOnce;
    const FILE: &str = "System/Boards.u";
    const CHOICE: &str = "Late.Choice";
    let system = switch_package("Boards").write_to_temp("late-model-switch/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\nPaths=*.utx\n").unwrap();
    for name in ["Early", "Late"] {
        std::fs::write(system.join(format!("{name}.utx")), switch_package(name).bytes()).unwrap();
    }
    let root = system.parent().unwrap();
    let mut app = load::tests::host();
    let world = app.world_mut();
    let mut library = Library::new(None);
    let mut built = library.open(root, FILE).unwrap().0.clone();
    assert!(built.export_by_path("Early.Choice").is_some());
    let (package, export) = built.export_by_path(CHOICE).unwrap();
    let mut play = PlayWorld::with_actors([]);
    play.select_material(CHOICE, "Late.Night");
    world.resource_mut::<Play>().set(Some(play));
    world.run_system_once(scene::present_material_switches).unwrap();
    let mut session = world.resource_mut::<Session>();
    session.library = library;
    session.map_system = Some(Library::system_of(root, FILE));
    world.run_system_once(scene::present_material_switches).unwrap();
    let registered = world.resource_mut::<Session>().library.game(&system).unwrap().export_by_path(CHOICE).unwrap();
    assert_eq!(registered.1, export);
    assert_ne!(registered.0, package);

    let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let drawn = SpawnModel::Static { mesh: Arc::default(), sections: Vec::new() };
    for (path, model, adopted, pixel) in [("Props.Broken", None, false, 10), (PANEL, Some(drawn), true, 20)] {
        let materials = MaterialCache::default();
        let mut pending = PendingAssets::new(world.resource(), world.resource(), world.resource());
        let image = materials.images(&mut built, &mut pending, package, export_reference(export)).unwrap().image;
        let made = BuiltModel::new(&mut built, &materials, HashMap::new(), model);
        let game = built.clone();
        let build = ModelBuild { task: pool.spawn(async move { Ok((game, pending, made)) }) };
        let key = static_model_key(path, &[]);
        world.resource_mut::<SpawnedActors>().spawn_builds.insert(key.clone(), build);
        wait_for_builds(world);
        let shown = |world: &bevy::ecs::world::World| world.resource::<Assets<Image>>().get(&image).unwrap().data.as_ref().unwrap()[0];
        world.run_system_once(present_spawned).unwrap();
        assert!(world.resource::<SpawnedActors>().spawn_models.contains_key(&key));
        assert_eq!((shown(world), world.resource::<MaterialSwitches>().needs_refresh()), (10, adopted));
        world.run_system_once(scene::present_material_switches).unwrap();
        assert_eq!((shown(world), world.resource::<MaterialSwitches>().needs_refresh()), (pixel, false));
    }
}

#[test]
fn a_texture_build_stays_pending_after_it_finishes_until_it_is_taken_in() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<SpawnedActors>();
    assert_eq!(world.resource::<SpawnedActors>().pending(), 0);
    let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let task = pool.spawn(async { std::thread::Result::<(Game, PendingAssets, Option<ActorTexture>)>::Err(Box::new(())) });
    let image = Assets::<Image>::default().reserve_handle();
    world.resource_mut::<SpawnedActors>().texture_builds.insert("Fx.Spark".to_owned(), TextureBuild { image, task });
    wait_for_builds(&world);
    assert_eq!(world.resource::<SpawnedActors>().pending(), 1);
    world.resource_mut::<SpawnedActors>().texture_builds.clear();
    assert_eq!(world.resource::<SpawnedActors>().pending(), 0);
}

#[test]
fn a_canvas_sprite_never_takes_the_image_reserved_for_a_texture_still_being_read() {
    use bevy::ecs::system::RunSystemOnce;
    const PATH: &str = "Icons.First";
    fn read(mut session: ResMut<Session>, mut spawned: ResMut<SpawnedActors>, assets: AssetStores) -> Option<Handle<Image>> {
        session.canvas_texture(PATH, &mut spawned, &assets).map(|texture| texture.image)
    }
    let mut app = load::tests::host();
    let world = app.world_mut();
    let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let image = world.resource::<Assets<Image>>().reserve_handle();
    let build = TextureBuild { image: image.clone(), task: pool.spawn(std::future::pending()) };
    world.resource_mut::<SpawnedActors>().texture_builds.insert(PATH.to_owned(), build);
    assert_eq!(world.run_system_once(read).unwrap(), None);
    assert_eq!(world.resource::<SpawnedActors>().pending(), 1);
    for (texture, expected) in [(None, None), (Some(ActorTexture { image: image.clone(), texels: 64.0, source: p2_render::effects::particle_material::SpriteSource::Texture(None) }), Some(image))] {
        world.resource_mut::<SpawnedActors>().actor_textures.insert(PATH.to_owned(), texture);
        assert_eq!(world.run_system_once(read).unwrap(), expected);
    }
}

#[test]
fn a_skin_fade_keeps_one_model_and_its_pending_build_until_the_model_changes() {
    let (mut vm, actor) = mesh_fixture("static-skin-fade");
    let mesh = vm.stub(PANEL, STATIC_MESH_CLASS);
    assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
    let original = mesh_actor(&vm, actor).unwrap();
    let mut pending = SpawnedActors::default();
    let painted = |alpha, two_sided| {
        let mut mesh = original.clone();
        let tint = p2_render::world::level::TintedSkin { material: COATING.into(), color: [128, 64, 32, alpha], two_sided, alpha_blend: true };
        mesh.skins[1] = Some(SkinMaterial::Tinted(tint));
        mesh.skins.push(Some(SkinMaterial::Constant { color: [alpha; 4], two_sided: true, alpha_blend: false }));
        crate::play::Spawned { actor, mesh: Some(mesh), skeletal: None, emitter: None, sprite: None, corona: None, restyled: true }
    };
    for alpha in 0..=255 {
        let mut events = [painted(255 - alpha, false), painted(alpha, false)];
        latest_actor_looks(&mut events);
        assert!(pending.update_colors(&mut events[0]).is_none());
        let event = &mut events[1];
        assert_eq!(pending.update_colors(event), Some(vec![[255; 4], [128, 64, 32, alpha], [alpha; 4]]));
        assert_eq!(event.restyled, alpha == 0);
        let models = SpawnedActor::new(actor, event.mesh.take(), None);
        if alpha == 0 {
            assert_eq!(models.len(), 1);
            pending.spawn_waiting.extend(models);
        } else {
            assert!(models.is_empty());
        }
        assert_eq!(pending.pending(), 1);
        assert_eq!(pending.painted[&actor].model, pending.spawn_waiting[0].key);
    }

    let mut flags = painted(255, true);
    assert!(pending.update_colors(&mut flags).is_some());
    assert!(flags.restyled);
    assert_ne!(pending.painted[&actor].model, pending.spawn_waiting[0].key);
    let mut changed = painted(120, true);
    changed.mesh.as_mut().unwrap().static_mesh = "Props.Other".into();
    assert!(pending.update_colors(&mut changed).is_some());
    assert!(changed.restyled);
    changed.mesh = Some(original.clone());
    assert_eq!(pending.update_colors(&mut changed), Some(Vec::new()));
    assert!(changed.restyled && pending.painted.is_empty());
    assert!(pending.update_colors(&mut painted(120, true)).is_some());
    changed.mesh = None;
    assert_eq!(pending.update_colors(&mut changed), Some(Vec::new()));
    assert!(changed.restyled && pending.painted.is_empty());
}

#[test]
fn actor_sections_keep_vertex_light_only_from_fitting_instances_in_the_current_map() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_render::lighting::actor_light::Shading;

    let colors = vec![[13, 27, 38, 42], [86, 59, 73, 29], [96, 34, 57, 91]];
    let mut package = switch_package("Street");
    let class = package.class("StaticMeshInstance", None);
    package.static_mesh_instance(class, "Lamp", colors.clone());
    package.static_mesh_instance(class, "Other", vec![[255; 4]]);
    let system = package.write_to_temp("placed-light/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut loader = Loader::new(&system, &["*.u".into()]).unwrap();
    loader.load("Street").unwrap();
    let loader = Arc::new(loader);
    let mut app = load::tests::host();
    let world = app.world_mut();
    let root = system.parent().unwrap();
    let file = "System/Street.u";
    let mut session = world.resource_mut::<Session>();
    session.library = Library::new(None);
    session.library.open(root, file).unwrap();
    session.map_system = Some(Library::system_of(root, file));
    let play = PlayWorld::new(Vm::new(loader.clone()), loader, Vec3::ZERO, None);
    world.resource_mut::<Play>().set(Some(play));

    let (mut vm, object) = mesh_fixture("baked-light");
    let mesh = vm.stub(PANEL, STATIC_MESH_CLASS);
    assert!(vm.store.set(object, Actor::StaticMesh, Value::Object(Some(mesh))));
    let original = mesh_actor(&vm, object).unwrap();
    let (handle, mesh) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
    let sections = vec![SectionView::textured(handle, None); 2];
    let key = static_model_key(PANEL, &original.skins);
    world.resource_mut::<SpawnedActors>().spawn_models.insert(key, Some(SpawnModel::Static { mesh, sections }));

    for (index, (map, path, fits)) in (1..).zip([(file, "Street.Lamp", true), (file, "Street.Other", false), ("Maps/Park.fuk", "Street.Lamp", false)]) {
        let actor = ObjectId::from_index(index);
        world.resource_mut::<Session>().map = Some(map.to_owned());
        let placed = MeshActor { object: actor, movable: false, instance: Some(path.to_owned()), pick: LightPick { special_lit: true, baked: true }, ..original.clone() };
        world.resource_mut::<SpawnedActors>().spawn_waiting.extend(SpawnedActor::new(actor, Some(placed), None));
        world.run_system_once(present_spawned).unwrap();
        let mut count = 0;
        for lit in world.query::<&ActorLit>().iter(world).filter(|lit| lit.actor == actor) {
            let Shading::Vertices { pick, instance, .. } = &lit.shading else { panic!("expected vertex lighting") };
            assert!(pick.special_lit && pick.baked);
            assert_eq!(instance.as_ref().map(|saved| &saved.colors), fits.then_some(&colors), "{map}, {path}");
            assert!(instance.as_ref().is_none_or(|saved| saved.lights.is_empty()));
            count += 1;
        }
        assert_eq!(count, 2);
    }
}

#[test]
fn the_tint_cache_distinguishes_a_new_light_instance_and_light_group() {
    let (mut vm, actor) = mesh_fixture("tinted-lighting");
    let mesh = vm.stub(PANEL, STATIC_MESH_CLASS);
    assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
    let mut mesh = mesh_actor(&vm, actor).unwrap();
    mesh.skins[1] = Some(SkinMaterial::Constant { color: [15; 4], two_sided: true, alpha_blend: false });
    let mut pending = SpawnedActors::default();
    let mut rebuild = |mesh: &MeshActor| {
        let mut event = crate::play::Spawned { actor, mesh: Some(mesh.clone()), skeletal: None, emitter: None, sprite: None, corona: None, restyled: true };
        pending.update_colors(&mut event);
        event.restyled
    };
    assert!(rebuild(&mesh));
    assert!(!rebuild(&mesh));
    mesh.instance = Some("Street.Lamp".to_owned());
    assert!(rebuild(&mesh));
    mesh.pick.special_lit = true;
    assert!(rebuild(&mesh));
    mesh.pick.baked = true;
    assert!(rebuild(&mesh));
    assert!(!rebuild(&mesh));
}

#[test]
fn a_replaced_mesh_casts_live_shadows_unless_it_is_fixed_with_its_shadow_off() {
    use bevy::ecs::system::RunSystemOnce;
    use p2_render::world::view::NoSunCast;
    const FILE: &str = "System/Shadows.u";
    const FAR: &str = "Props.Far";

    let system = switch_package("Shadows").write_to_temp("replaced-mesh-shadows/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let root = system.parent().unwrap();
    let (mut vm, actor) = mesh_fixture("replaced-shadow");
    let mesh = vm.stub(PANEL, STATIC_MESH_CLASS);
    assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
    let original = mesh_actor(&vm, actor).unwrap();

    let mut app = load::tests::host();
    let world = app.world_mut();
    let mut library = Library::new(None);
    library.open(root, FILE).unwrap();
    let mut session = world.resource_mut::<Session>();
    session.library = library;
    session.map_system = Some(Library::system_of(root, FILE));
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    for path in [PANEL, FAR] {
        let (handle, mesh) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
        let sections = vec![SectionView::textured(handle, None); 2];
        world.resource_mut::<SpawnedActors>().spawn_models.insert(static_model_key(path, &original.skins), Some(SpawnModel::Static { mesh, sections }));
    }

    let levels = (Arc::<[(f32, usize)]>::from([(500.0, 1)]), vec![FAR.to_owned()]);
    let cases = [(false, false, false), (false, true, true), (true, false, true), (true, true, true)];
    for (index, ((movable, shadow_cast, live), lod)) in (1..).zip(cases.into_iter().flat_map(|case| [(case, None), (case, Some(levels.clone()))])) {
        let object = ObjectId::from_index(index);
        let count = if lod.is_some() { 4 } else { 2 };
        let models = SpawnedActor::new(object, Some(MeshActor { object, movable, shadow_cast, lod, ..original.clone() }), None);
        world.resource_mut::<SpawnedActors>().spawn_waiting.extend(models);
        world.run_system_once(present_spawned).unwrap();
        let markers: Vec<_> = world
            .query::<(&FollowActor, Has<NoSunCast>)>()
            .iter(world)
            .filter(|(follow, ..)| follow.actor == object)
            .map(|(_, no_sun)| no_sun)
            .collect();
        assert_eq!(markers, vec![!live; count], "movable {movable}, shadow_cast {shadow_cast}, {count} sections");
    }
}

#[test]
fn a_tinted_fixed_mesh_is_rebuilt_when_only_its_shadow_flag_changes() {
    let (mut vm, actor) = mesh_fixture("tinted-shadow-flag");
    let mesh = vm.stub(PANEL, STATIC_MESH_CLASS);
    assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
    let original = MeshActor { movable: false, ..mesh_actor(&vm, actor).unwrap() };
    let mut pending = SpawnedActors::default();
    for (shadow_cast, alpha, rebuilt) in [(true, 10, true), (true, 20, false), (false, 20, true), (false, 30, false), (true, 30, true)] {
        let mut mesh = MeshActor { shadow_cast, ..original.clone() };
        mesh.skins[1] = Some(SkinMaterial::Constant { color: [alpha; 4], two_sided: true, alpha_blend: false });
        let mut event = crate::play::Spawned { actor, mesh: Some(mesh), skeletal: None, emitter: None, sprite: None, corona: None, restyled: true };
        assert_eq!(pending.update_colors(&mut event), Some(vec![[255; 4], [alpha; 4]]));
        assert_eq!((event.restyled, event.mesh.is_some()), (rebuilt, rebuilt), "shadow_cast {shadow_cast}, alpha {alpha}");
    }
}
