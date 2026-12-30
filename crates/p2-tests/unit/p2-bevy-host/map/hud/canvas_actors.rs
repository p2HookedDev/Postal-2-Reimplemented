use super::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;
use bevy::math::Quat;
use crate::play::{ActorPose, CanvasMesh};
use p2_render::world::scene::Skin;

#[path = "markers.rs"]
mod markers;

#[path = "canvas_sprites.rs"]
mod canvas_sprites;

fn register_model(world: &mut World, path: &str) -> Arc<CanvasMesh> {
    let item = AnimatedMesh::two_bones();
    let mut section = SectionView::textured(Handle::default(), None);
    section.skin = Some(Skin { inverse_bindposes: Handle::default(), bind: Arc::from([Transform::IDENTITY; 2]) });
    let key = ModelKey::Skeletal { path: path.into(), skins: vec![] };
    let model = SpawnModel::Skeletal { mesh: Arc::clone(&item.mesh), sections: vec![section], animated: item };
    world.resource_mut::<SpawnedActors>().spawn_models.insert(key, Some(model));
    Arc::new(CanvasMesh { path: path.into(), skins: vec![], static_mesh: false, unlit: true })
}

fn sample(model: &Arc<CanvasMesh>, x: f32) -> CanvasDraw {
    let pose = ActorPose {
        base: None, blends: vec![], scales: vec![], controls: vec![], directions: vec![], root_pin: Some([x, 0.0, 0.0]), vertex: None,
    };
    let place = p2_render::lighting::actor_light::ActorPlace { location: [x, 0.0, 0.0].into(), rotation: Default::default(), glow: 0 };
    CanvasDraw { root: None, children: Vec::new(), place, model: Some(Arc::clone(model)), effect: None, pre_pivot: Default::default(), pose: Some(Box::new(pose)), ragdoll: None }
}

const ON: Option<CanvasEffect> = Some(CanvasEffect::Particle { shown: Some(true) });
const OFF: Option<CanvasEffect> = Some(CanvasEffect::Particle { shown: Some(false) });
const UNSAMPLED: Option<CanvasEffect> = Some(CanvasEffect::Particle { shown: None });

fn flash_draw(root: Option<DrawKey>, effect: Option<CanvasEffect>) -> CanvasDraw {
    let place = p2_render::lighting::actor_light::ActorPlace { location: Vector::ZERO, rotation: Rotator::ZERO, glow: 0 };
    CanvasDraw { root, children: Vec::new(), place, model: None, effect, pre_pivot: Vector::ZERO, pose: None, ragdoll: None }
}

#[test]
fn each_canvas_occurrence_uses_its_own_model_and_joints_even_in_one_slot() {
    let mut app = load::tests::host();
    let world = app.world_mut();
    let actor = ObjectId::from_index(1);
    let [left, right] = ["Left", "Right"].map(|path| register_model(world, path));
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    let show = |world: &mut World, models: [&Arc<CanvasMesh>; 2], pins: [f32; 2]| {
        let draws = models.iter().enumerate().map(|(i, model)| ((actor, i), sample(model, pins[i]))).collect();
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(vec![marker(actor, 0), marker(actor, 1)], draws);
        world.run_system_once(present_canvas_actors).unwrap();
        let mut sections: Vec<_> = world.query::<(Entity, &CanvasDrawn, &SkinnedMesh, &ChildOf, &OverlaySlot)>().iter(world)
            .map(|(entity, drawn, skin, parent, slot)| {
                let i = drawn.0;
                let held = world.resource::<Hud>().canvas_actors.iter().find(|call| call.entity == parent.parent()).unwrap();
                assert_eq!((held.actor, held.call, held.model.path.as_str()), (actor, i, models[i].path.as_str()));
                assert_eq!(slot.0, Some(0));
                let pin = world.get::<Transform>(skin.joints[0]).unwrap().translation;
                assert_eq!(pin, Vec3::X * pins[i]);
                (i, entity, skin.joints[0])
            }).collect();
        sections.sort_unstable_by_key(|s| s.0);
        assert_eq!(sections.len(), 2);
        assert_ne!(sections[0].2, sections[1].2);
        sections
    };
    let before = show(world, [&left, &right], [1.0, 9.0]);
    assert_eq!(show(world, [&left, &right], [4.0, 8.0]), before);
    let same = show(world, [&left, &left], [2.0, 5.0]);
    assert_eq!(before[0], same[0]);
    assert_ne!(before[1].1, same[1].1);
    assert!(world.get_entity(before[1].2).is_err());
    assert!(world.resource::<Animated>().0.is_empty());
}

fn child_on(actor: ObjectId, call: usize, base: ObjectId, bone: &str, x: f32) -> crate::play::CanvasChild {
    let attachment = crate::actors::BoneAttachment {
        base,
        bone: Arc::from(bone),
        bone_id: p2_unreal::NameId::NONE,
        relative_location: [x, 0.0, 0.0].into(),
        relative_rotation: Default::default(),
    };
    crate::play::CanvasChild { key: (actor, call), scale: [1.0; 3].into(), attachment }
}

#[test]
fn repeated_parent_draws_place_separate_children_on_the_current_bones() {
    let mut app = load::tests::host();
    let world = app.world_mut();
    let [base, child] = [1, 2].map(ObjectId::from_index);
    let [body, part] = ["Body", "Part"].map(|path| register_model(world, path));
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    let show = |world: &mut World, split, pins: [f32; 2], second: bool| {
        let mut items = vec![marker(base, 0), marker(base, 0)];
        if let CanvasItem::Actor { location, scale, clear_z, .. } = &mut items[1] {
            *location = [40.0, 0.0, 0.0].into();
            *scale = [2.0; 3].into();
            *clear_z = split;
        }
        let mut draws = crate::play::CanvasDraws::default();
        for (i, pin) in pins.into_iter().enumerate() {
            let mut draw = sample(&body, pin);
            if i == 0 || second {
                draw.children.push(child_on(child, i, base, "b1", 3.0));
                draws.insert((child, i), CanvasDraw { root: Some((base, i)), ..sample(&part, pin + 1.0) });
            }
            draws.insert((base, i), draw);
        }
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(items, draws);
        world.run_system_once(present_canvas_actors).unwrap();
        let mut children: Vec<_> = world.query::<(&FollowActor, &CanvasDrawn, &Transform, &OverlaySlot, &SkinnedMesh, &ChildOf)>().iter(world)
            .filter(|(follow, ..)| follow.actor == child)
            .filter(|(.., parent)| world.get::<Visibility>(parent.parent()) != Some(&Visibility::Hidden))
            .map(|(_, call, transform, slot, skin, _)| {
                let pin = world.get::<Transform>(skin.joints[0]).unwrap().translation.x;
                (call.0, transform.translation.x, slot.0, pin)
            }).collect();
        children.sort_unstable_by_key(|child| child.0);
        children
    };
    assert_eq!(show(world, false, [1.0, 4.0], true), [(0, 14.0, Some(0), 2.0), (1, 40.0 + 2.0 * (10.0 + 4.0 + 3.0), Some(0), 5.0)]);
    assert_eq!(show(world, true, [5.0, 2.0], true), [(0, 18.0, Some(0), 6.0), (1, 40.0 + 2.0 * (10.0 + 2.0 + 3.0), Some(1), 3.0)]);
    assert_eq!(show(world, false, [3.0, 2.0], false), [(0, 16.0, Some(0), 4.0)]);
    assert!(world.resource::<Play>().world().unwrap().shown.places.bone_frame(child).is_none());
}

fn marker(actor: ObjectId, step: i32) -> CanvasItem {
    let x = step as f32;
    CanvasItem::Actor {
        actor, wireframe: false, clear_z: false, fov: 90.0,
        location: [x, 0.0, 0.0].into(), rotation: [0, 0, step].into(), scale: [1.0 + x; 3].into(),
        view: Some(([0.0, x, 0.0].into(), [0, step, 0].into())),
    }
}

#[test]
fn canvas_flash_follows_the_drawn_bone_without_rewriting_world_placement() {
    use crate::play::{ActorSnapshot, BoneFrame};
    use p2_render::effects::particle_frame::DrawnParticles;

    let mut app = load::tests::host();
    let world = app.world_mut();
    let [base, flash] = [1, 2].map(ObjectId::from_index);
    let body = register_model(world, "Body");
    let zone = ZoneCulled { zones: vec![1], min: [0.0; 3], max: [1.0; 3], only_from: None };
    let parent = world.spawn((Transform::IDENTITY, Visibility::Hidden, zone, LayeredByZone)).id();
    world.spawn((Transform::IDENTITY, SceneView::default()));
    world.resource_mut::<Particles>().add_flash(flash, parent);
    let mut snapshot = ActorSnapshot::kept_at([5.0; 3], Some(base));
    snapshot.seen = crate::play::Seen::Nowhere;
    let mut play = PlayWorld::with_actors([(flash, snapshot)]);
    play.set_hud_view(p2_unreal::PlayerView {
        actor: None, location: [4.0, 0.0, 0.0].into(), rotation: [0; 3].into(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0,
    });
    let stale = BoneFrame::of(Mat4::from_translation(Vec3::X * 99.0));
    play.shown.places.put_on_bone(flash, base, stale, stale);
    play.present_step(1.0 / 60.0);
    world.resource_mut::<Play>().set(Some(play));
    for (pins, first, expected) in [
        (vec![1.0, 7.0], Some(0), 14.0),
        (vec![1.0, 7.0], Some(1), 20.0),
        (vec![5.0], Some(0), 18.0),
        (vec![1.0], None, 99.0),
        (vec![], None, 99.0),
    ] {
        let mut draws = crate::play::CanvasDraws::default();
        let mut items = Vec::new();
        for (i, pin) in pins.into_iter().enumerate() {
            let mut draw = sample(&body, pin);
            if let Some(call) = first.and_then(|start| i.checked_sub(start)) {
                draw.children.push(child_on(flash, call, base, "b1", 3.0));
                draws.insert((flash, call), flash_draw(Some((base, i)), ON));
            }
            draws.insert((base, i), draw);
            let mut item = marker(base, 0);
            if let CanvasItem::Actor { clear_z, view, .. } = &mut item {
                *clear_z = true;
                *view = Some(([(i * 2) as f32, 0.0, 0.0].into(), [0; 3].into()));
            }
            items.push(item);
        }
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(items, draws);
        world.run_system_once(present_canvas_actors).unwrap();
        world.run_system_once(particles::present_particles).unwrap();
        let drawn = &world.resource::<DrawnParticles>().actors;
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].overlay, first);
        assert_eq!((drawn[0].seen, drawn[0].drawn), (first.is_some(), first.is_some()));
        assert_eq!(drawn[0].place.unwrap().x, expected);
        let sprites = &drawn[0].emitters[0].sprites;
        assert_eq!(sprites.len(), usize::from(first.is_some()));
        if let Some(sprite) = sprites.first() {
            assert_eq!(sprite.location.x, expected);
        }
        assert_eq!(world.get::<Visibility>(parent), Some(&Visibility::Inherited));
        assert!(world.get::<ZoneCulled>(parent).is_none());
        let shift = first.map_or(0.0, |i| 4.0 - (i * 2) as f32);
        assert!((world.get::<Transform>(parent).unwrap().translation - Vec3::X * shift).length() < 0.001);
        assert_eq!(world.resource::<Play>().world().unwrap().place(flash).unwrap().0.x, 99.0);
    }
}

#[test]
fn the_particle_show_flag_hides_and_restores_an_unchanged_canvas_flash() {
    use crate::play::ActorSnapshot;
    use p2_render::effects::particle_frame::DrawnParticles;
    use p2_unreal::{SHOW_ACTORS, SHOW_PARTICLES};

    let mut app = load::tests::host();
    let world = app.world_mut();
    let [base, flash] = [1, 2].map(ObjectId::from_index);
    let body = register_model(world, "Body");
    let parent = world.spawn((Transform::IDENTITY, Visibility::Hidden)).id();
    world.spawn((Transform::IDENTITY, SceneView::default()));
    world.resource_mut::<Particles>().add_flash(flash, parent);
    let mut snapshot = ActorSnapshot::kept_at([5.0; 3], Some(base));
    snapshot.seen = crate::play::Seen::Nowhere;
    let mut play = PlayWorld::with_actors([(flash, snapshot)]);
    let mut weapon = sample(&body, 1.0);
    weapon.children.push(child_on(flash, 0, base, "b1", 3.0));
    let child = flash_draw(Some((base, 0)), UNSAMPLED);
    play.show_canvas(vec![marker(base, 0)], [((base, 0), weapon), ((flash, 0), child)].into_iter().collect());
    world.resource_mut::<Play>().set(Some(play));
    world.run_system_once(present_canvas_actors).unwrap();
    let mut placed = None;
    for shown in [true, false, false, true] {
        let mut play = world.resource_mut::<Play>();
        let play = play.world_mut().unwrap();
        play.set_show_flags(if shown { SHOW_ACTORS | SHOW_PARTICLES } else { SHOW_ACTORS });
        play.present_step(1.0 / 60.0);
        world.run_system_once(particles::present_particles).unwrap();
        let drawn = &world.resource::<DrawnParticles>().actors;
        assert_eq!(drawn.len(), 1);
        assert_eq!((drawn[0].seen, drawn[0].drawn, drawn[0].overlay), (shown, shown, Some(0)));
        let sprites: Vec<_> = drawn[0].emitters[0].sprites.iter().map(|sprite| sprite.location.x).collect();
        assert_eq!(sprites, if shown { vec![14.0] } else { vec![] });
        assert_eq!(world.resource::<Particles>().particle_counts(), (1, 1));
        assert_eq!(world.get::<Visibility>(parent), Some(&Visibility::Inherited));
        let root = world.entity(parent);
        let changes = (root.get_ref::<Transform>().unwrap().last_changed(), root.get_ref::<Visibility>().unwrap().last_changed());
        assert_eq!(*placed.get_or_insert(changes), changes);
    }
}

#[test]
fn canvas_wireframe_is_ready_on_the_first_frame_and_on_mesh_replacement() {
    use bevy::ecs::schedule::IntoScheduleConfigs;

    let mut app = load::tests::host();
    app.init_resource::<Assets<WireframeMaterial>>()
        .insert_resource(WireframeConfig { default_line_width: 2.0, ..Default::default() })
        .add_systems(bevy::app::PostUpdate, (present_canvas_actors.in_set(MapSystems::Present), show_wire_copies.after(MapSystems::Present)));
    let world = app.world_mut();
    let [base, part] = [1, 2].map(ObjectId::from_index);
    let [left, right] = ["Left", "Right"].map(|path| register_model(world, path));
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    let mut previous = Vec::new();
    for (model, wireframe) in [(&left, true), (&left, false), (&right, true), (&right, false)] {
        let mut item = marker(base, 0);
        if let CanvasItem::Actor { wireframe: wire, .. } = &mut item {
            *wire = wireframe;
        }
        let mut body = sample(model, 1.0);
        body.children.push(child_on(part, 0, base, "b1", 2.0));
        let child = CanvasDraw { root: Some((base, 0)), ..sample(model, 2.0) };
        let draws = [((base, 0), body), ((part, 0), child)].into_iter().collect();
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(vec![item], draws);
        world.run_schedule(bevy::app::PostUpdate);
        let mut copies = Vec::new();
        for (entity, _, layers, skin, copy) in world.query::<(Entity, &CanvasDrawn, &RenderLayers, &SkinnedMesh, Option<&WireCopy>)>().iter(world) {
            let wire = copy.expect("each section has its wireframe on the spawn frame").0;
            let material = world.get::<Mesh3dWireframe>(wire).unwrap();
            assert_eq!(world.resource::<Assets<WireframeMaterial>>().get(&material.0).unwrap().line_width, 2.0);
            assert_eq!(world.get::<ChildOf>(wire).unwrap().parent(), entity);
            assert_eq!(world.get::<SkinnedMesh>(wire).unwrap().joints, skin.joints);
            assert_eq!(world.get::<OverlaySlot>(wire).unwrap().0, Some(0));
            assert_eq!(*world.get::<Visibility>(wire).unwrap(), if wireframe { Visibility::Inherited } else { Visibility::Hidden });
            assert_eq!(*layers == RenderLayers::none(), wireframe);
            copies.push(wire);
        }
        assert_eq!(copies.len(), 2);
        copies.sort_unstable();
        if wireframe {
            assert!(previous.iter().all(|&id| world.get_entity(id).is_err()));
        } else {
            assert_eq!(copies, previous);
        }
        previous = copies;
    }
}

#[test]
fn attachments_follow_the_mesh_in_the_draw_camera_on_both_axis_systems() {
    let weapon = FollowActor {
        actor: ObjectId::from_index(1), scale: [1.25; 3].into(), pre_pivot: [2.0, 3.0, 5.0].into(),
        skeletal: Some(([0.75; 3].into(), [1.0, 2.0, 4.0].into(), [0, 8192, 0].into())),
    };
    let child = FollowActor {
        actor: ObjectId::from_index(2), scale: [0.75; 3].into(), pre_pivot: [1.0, 0.0, -2.0].into(), skeletal: None,
    };
    let drawn = weapon.mesh_matrix([20.0, 3.0, -7.0].into(), [4096, 0, 8192].into()).unwrap();
    let bone = Mat4::from_rotation_translation(Quat::from_rotation_z(0.35), Vec3::new(4.0, -1.0, 3.0));
    let camera = Mat4::from_rotation_translation(Quat::from_rotation_y(0.5), Vec3::new(0.0, 7.0, -3.0));
    for view in [None, Some(camera)] {
        let draw = ModelDraw {
            key: (child.actor, 0), slot: 1, wireframe: false, scale: child.scale,
            view, place: DrawPlace::Bone(drawn * bone),
        };
        let actual = draw.transform(&child);
        let expected = crate::animation::attached_transform(&child, drawn * bone);
        let expected = view.map_or(expected.to_matrix(), |view| view * expected.to_matrix());
        assert!(actual.to_matrix().abs_diff_eq(expected, 0.0001), "{actual:?} {expected:?}");
    }
    let pose = CanvasPose::new(&AnimatedMesh::two_bones());
    assert!(pose.body(Mat4::IDENTITY, [0.0, 1.0, 1.0].into(), Vector::ZERO).is_none());
}

#[test]
fn a_long_trail_keeps_each_transform_and_numbers_occurrences_per_actor() {
    let [tail, head] = [1, 2].map(ObjectId::from_index);
    let mut items: Vec<_> = (0..32).map(|step| marker(tail, step)).collect();
    items.insert(3, marker(head, 0));
    let mut plans = Vec::new();
    let calls = canvas_draws(&items, &mut plans);
    assert_eq!(calls.len(), items.len());
    assert_eq!(plans, [p2_unreal::SlotPlan { fov: 90.0, clear_z: false }]);
    for (index, &(actor, occurrence, slot, item)) in calls.iter().enumerate() {
        let expected = if index == 3 { (head, 0) } else { (tail, index - usize::from(index > 3)) };
        assert_eq!((actor, occurrence), expected);
        assert_eq!(slot, 0);
        assert_eq!(*item, marker(actor, occurrence as i32));
    }
}

#[test]
fn alternating_images_and_actors_keep_every_draw_and_reset_for_the_next_frame() {
    let actor = ObjectId::from_index(9);
    let image = CanvasItem::Tile {
        material: "Map".into(), position: [0.0; 2], size: [128.0; 2], uv: [0.0; 4], color: [255; 4], style: 1,
    };
    let items: Vec<_> = (0..80).flat_map(|i| [image.clone(), marker(actor, i)]).collect();
    let mut plans = Vec::new();
    let draws = canvas_draws(&items, &mut plans);
    assert_eq!(plans.len(), 80);
    assert_eq!(plans, p2_unreal::slot_plans(&items));
    assert_eq!(draws.len(), plans.len());
    for (index, call) in draws.iter().enumerate() {
        assert_eq!(*call, (actor, index, index, &items[index * 2 + 1]));
    }
    assert_eq!(canvas_draws(&items[158..], &mut plans), [(actor, 0, 0, &items[159])]);
    assert_eq!(plans.len(), 1);
    assert!(canvas_draws(&[], &mut plans).is_empty());
    assert!(plans.is_empty());
}

#[test]
fn pending_model_keeps_the_old_call_until_ready_or_failed() {
    use std::task::Poll::{Pending, Ready};
    let actor = ObjectId::from_index(1);
    let mut world = World::new();
    let [first, second, replacement] = std::array::from_fn(|_| world.spawn_empty().id());
    let model = Arc::new(CanvasMesh { path: "Left".into(), skins: vec![], static_mesh: false, unlit: false });
    let make = |call, entity, slot| CanvasActor {
        actor, call, entity, root: None, slot: Some(slot), model: Arc::clone(&model), pose: None, vertex: None, pre_pivot: Default::default(), mirrored: false,
    };
    let mut shown = vec![make(0, first, 0), make(1, second, 1)];
    assert_eq!(replace_canvas_call(&mut shown, Some(1), Pending), None);
    assert_eq!(shown[1].entity, second);
    assert_eq!(replace_canvas_call(&mut shown, Some(1), Ready(Some(make(1, replacement, 2)))), Some(second));
    assert!(shown[1].entity == replacement && shown[1].slot == Some(2));
    assert_eq!(replace_canvas_call(&mut shown, Some(0), Ready(None)), Some(first));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].entity, replacement);
}

#[test]
fn a_wireframe_call_shows_only_the_edges_and_a_plain_call_only_the_fill() {
    let (slot, moved) = (OverlaySlot(Some(0)), OverlaySlot(Some(1)));
    assert_eq!(wire_changes(true, (Visibility::Inherited, slot), true, slot), (None, None));
    assert_eq!(wire_changes(true, (Visibility::Hidden, slot), false, slot), (Some(Visibility::Inherited), Some(Fill::Hide)));
    assert_eq!(wire_changes(true, (Visibility::Inherited, slot), true, moved), (Some(Visibility::Inherited), Some(Fill::Hide)));
    assert_eq!(wire_changes(false, (Visibility::Inherited, slot), true, slot), (Some(Visibility::Hidden), Some(Fill::Show)));
    assert_eq!(wire_changes(false, (Visibility::Hidden, slot), false, slot), (None, None));
    assert_eq!(wire_changes(false, (Visibility::Hidden, slot), false, moved), (Some(Visibility::Hidden), None));
}

#[test]
fn one_emitter_shows_at_every_canvas_occurrence_from_one_simulation() {
    use crate::play::{ActorSnapshot, BoneFrame};
    use p2_render::effects::particle_draw::{draw_particles, init_drawing_resources};
    use p2_render::effects::particle_frame::{DrawnParticles, EmitterLook};
    use p2_render::world::translucent_order::TranslucentDraw;

    #[derive(Clone, Copy)]
    struct Call {
        pin: f32,
        clear_z: bool,
        eye: f32,
        yaw: i32,
    }

    let mut app = load::tests::host();
    init_drawing_resources(&mut app);
    let world = app.world_mut();
    let [base, flash] = [1, 2].map(ObjectId::from_index);
    let body = register_model(world, "Body");
    let parent = world.spawn((Transform::IDENTITY, Visibility::Inherited)).id();
    world.spawn((Transform::IDENTITY, SceneView::default()));
    let mut particles = world.resource_mut::<Particles>();
    particles.add_flash(flash, parent);
    particles.born.push(EmitterLook { after_serial: 0, parent, order: 0, image: Handle::default(), props: Default::default(), name: String::new(), fogless: false });
    let eye = SceneView::look_from([4.0, 0.0, 0.0].into(), [0; 3].into(), Vec3::ZERO);
    let held = Transform::from_translation(eye.position).with_rotation(eye.rotation);
    world.insert_resource(OverlayLook(Some(held)));
    let mut play = PlayWorld::with_actors([(flash, ActorSnapshot::kept_at([5.0; 3], Some(base)))]);
    play.set_hud_view(p2_unreal::PlayerView {
        actor: None, location: [4.0, 0.0, 0.0].into(), rotation: [0; 3].into(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0,
    });
    let in_world = BoneFrame::of(Mat4::from_translation(Vec3::X * 99.0));
    play.shown.places.put_on_bone(flash, base, in_world, in_world);
    world.resource_mut::<Play>().set(Some(play));

    let show = |world: &mut World, calls: &[Call]| {
        let mut draws = crate::play::CanvasDraws::default();
        let mut items = Vec::new();
        for (i, call) in calls.iter().enumerate() {
            let mut draw = sample(&body, call.pin);
            draw.children.push(child_on(flash, i, base, "b1", 3.0));
            draws.insert((flash, i), flash_draw(Some((base, i)), ON));
            draws.insert((base, i), draw);
            let mut item = marker(base, 0);
            if let CanvasItem::Actor { clear_z, view, .. } = &mut item {
                *clear_z = call.clear_z;
                *view = Some(([call.eye, 0.0, 0.0].into(), [0, call.yaw, 0].into()));
            }
            items.push(item);
        }
        let mut play = world.resource_mut::<Play>();
        let play = play.world_mut().unwrap();
        play.show_canvas(items, draws);
        play.present_step(1.0 / 60.0);
        world.run_system_once(present_canvas_actors).unwrap();
        world.run_system_once(particles::present_particles).unwrap();
        world.run_system_once(draw_particles).unwrap();

        let drawn = world.resource::<DrawnParticles>();
        assert_eq!(drawn.actors.len(), 1);
        assert_eq!(world.resource::<Particles>().particle_counts(), (1, 1));
        assert_eq!(world.resource::<Play>().world().unwrap().emitter_reports.len(), 1);
        let serial = drawn.actors[0].emitters[0].sprites[0].serial;
        for slot in drawn.actors.iter().chain(drawn.repeats.iter().map(|repeat| &repeat.shown)).filter(|slot| slot.seen) {
            let [sprite] = slot.emitters[0].sprites[..] else { panic!("one sprite at each place") };
            assert_eq!(sprite.serial, serial);
            assert_eq!(world.resource::<Particles>().emitter_of(slot.parent).map(|(actor, _)| actor), Some(flash));
            let right = world.get::<Transform>(slot.parent).unwrap().rotation * Vec3::from(to_bevy(sprite.right));
            let expected = if slot.overlay.is_some() { eye.rotation * Vec3::X } else { Vec3::X };
            assert!(right.normalize().abs_diff_eq(expected, 0.001), "particle facing {right} differs from camera right {expected}");
            let local_eye = Vec3::from_array(to_bevy(slot.eye.unwrap()));
            let displayed_eye = world.get::<Transform>(slot.parent).unwrap().transform_point(local_eye);
            let actual = if slot.overlay.is_some() { eye.position } else { Vec3::ZERO };
            assert!(displayed_eye.abs_diff_eq(actual, 0.001), "particle eye {displayed_eye} differs from camera at {actual}");
        }

        let mut shown: Vec<_> = world.query::<(Entity, &Transform, &Visibility, &ChildOf, Option<&OverlaySlot>, &TranslucentDraw)>().iter(world)
            .filter(|(_, _, visibility, _, _, draw)| **visibility == Visibility::Inherited && matches!(draw, TranslucentDraw::Part { .. }))
            .map(|(entity, at, _, parent, overlay, _)| {
                let x = world.get::<Transform>(parent.parent()).unwrap().transform_point(at.translation).x;
                (overlay.and_then(|overlay| overlay.0), x.round() as i32, entity)
            }).collect();
        shown.sort_unstable_by_key(|&(overlay, x, _)| (overlay, x));
        shown
    };
    let places = |shown: &[(Option<usize>, i32, Entity)]| shown.iter().map(|&(overlay, x, _)| (overlay, x)).collect::<Vec<_>>();
    let straight = |pin, clear_z, eye| Call { pin, clear_z, eye, yaw: 0 };

    let alone = show(world, &[straight(1.0, false, 4.0)]);
    assert_eq!(places(&alone), [(Some(0), 14)]);
    assert!(world.resource::<DrawnParticles>().repeats.is_empty());

    let grouped = show(world, &[straight(1.0, false, 4.0), straight(7.0, false, 0.0)]);
    assert_eq!(places(&grouped), [(Some(0), 14), (Some(0), 24)]);
    assert_eq!(grouped[0].2, alone[0].2);

    let split = show(world, &[straight(1.0, true, 4.0), Call { pin: 7.0, clear_z: true, eye: 20.0, yaw: 16384 }]);
    assert_eq!(places(&split), [(Some(0), 14), (Some(1), 4)]);
    assert_eq!([split[0].2, split[1].2], [grouped[0].2, grouped[1].2]);

    let single = show(world, &[straight(5.0, false, 0.0)]);
    assert_eq!(places(&single), [(Some(0), 22)]);

    let again = show(world, &[straight(3.0, false, 4.0), straight(5.0, false, 4.0)]);
    assert_eq!(places(&again), [(Some(0), 16), (Some(0), 18)]);
    assert_eq!([again[0].2, again[1].2], [grouped[0].2, grouped[1].2], "the copy is reused");

    let returned = show(world, &[]);
    assert_eq!(places(&returned), [(None, 99)]);
    assert_eq!(returned[0].2, alone[0].2);

    let mut gone = ActorSnapshot::kept_at([0.0; 3], None);
    gone.gone = true;
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([(flash, gone)])));
    world.run_system_once(particles::present_particles).unwrap();
    world.run_system_once(draw_particles).unwrap();
    assert!(world.resource::<DrawnParticles>().repeats.is_empty());
    for (_, _, entity) in again {
        assert!(world.get_entity(entity).is_err());
    }
}

const WEAPON: ObjectId = ObjectId::from_index(1);
const FLASH: ObjectId = ObjectId::from_index(2);
const FRAME: f32 = 1.0 / 60.0;
const TURNED: Rotator = Rotator::new(0, 16384, 0);

struct FlashCall {
    on_weapon: bool,
    x: f32,
    eye: f32,
    effect: Option<CanvasEffect>,
}

fn direct(x: f32, effect: Option<CanvasEffect>) -> FlashCall {
    FlashCall { on_weapon: false, x, eye: 4.0, effect }
}

fn on_weapon(pin: f32, effect: Option<CanvasEffect>) -> FlashCall {
    FlashCall { on_weapon: true, x: pin, eye: 4.0, effect }
}

struct FlashHost {
    app: bevy::app::App,
    weapon: Arc<CanvasMesh>,
    parent: Entity,
    camera: Entity,
}

impl FlashHost {
    fn new(seen: crate::play::Seen) -> Self {
        let mut app = load::tests::host();
        let world = app.world_mut();
        let weapon = register_model(world, "Weapon");
        let parent = world.spawn((Transform::IDENTITY, Visibility::Inherited)).id();
        let camera = world.spawn((Transform::IDENTITY, SceneView::default())).id();
        world.resource_mut::<Particles>().add_flash(FLASH, parent);
        let mut snapshot = crate::play::ActorSnapshot::kept_at([5.0; 3], Some(WEAPON));
        snapshot.seen = seen;
        let mut play = PlayWorld::with_actors([(FLASH, snapshot)]);
        play.set_hud_view(p2_unreal::PlayerView {
            actor: None, location: [4.0, 0.0, 0.0].into(), rotation: Rotator::ZERO, behind: false, interpolating: false, cutscene: false, bob_time: 0.0,
        });
        let in_world = BoneFrame::of(Mat4::from_translation(Vec3::X * 99.0));
        play.shown.places.put_on_bone(FLASH, WEAPON, in_world, in_world);
        world.resource_mut::<Play>().set(Some(play));
        Self { app, weapon, parent, camera }
    }

    fn play(&mut self) -> &mut PlayWorld {
        self.app.world_mut().resource_mut::<Play>().into_inner().world_mut().unwrap()
    }

    fn draw(&mut self, calls: &[FlashCall]) -> Vec<(Option<usize>, i32)> {
        let directs = calls.iter().filter(|call| !call.on_weapon).count();
        let mut next = [0, directs];
        let mut items = Vec::new();
        let mut draws = crate::play::CanvasDraws::default();
        for call in calls {
            let number = &mut next[usize::from(call.on_weapon)];
            let root = call.on_weapon.then(|| (WEAPON, *number - directs));
            draws.insert((FLASH, *number), flash_draw(root, call.effect.clone()));
            if let Some(root) = root {
                let mut weapon = sample(&self.weapon, call.x);
                weapon.children.push(child_on(FLASH, *number, WEAPON, "b1", 3.0));
                draws.insert(root, weapon);
            }
            *number += 1;
            let mut item = marker(if call.on_weapon { WEAPON } else { FLASH }, 0);
            if let CanvasItem::Actor { location, rotation, clear_z, view, .. } = &mut item {
                *clear_z = true;
                *view = Some(([call.eye, 0.0, 0.0].into(), Rotator::ZERO));
                if !call.on_weapon {
                    (*location, *rotation) = ([call.x, 0.0, 0.0].into(), TURNED);
                }
            }
            items.push(item);
        }
        self.play().show_canvas(items, draws);
        self.present(FRAME)
    }

    fn present(&mut self, step: f32) -> Vec<(Option<usize>, i32)> {
        use p2_render::effects::particle_frame::DrawnParticles;
        self.play().present_step(step);
        let world = self.app.world_mut();
        world.run_system_once(present_canvas_actors).unwrap();
        world.run_system_once(particles::present_particles).unwrap();
        assert_eq!(world.resource::<Particles>().particle_counts(), (1, 1));
        assert_eq!(world.resource::<Play>().world().unwrap().emitter_reports.len(), 1);
        let drawn = world.resource::<DrawnParticles>();
        assert_eq!(drawn.actors.len(), 1);
        let mut places = Vec::new();
        for slot in drawn.actors.iter().chain(drawn.repeats.iter().map(|repeat| &repeat.shown)) {
            assert_eq!(slot.emitters[0].sprites.len(), usize::from(slot.seen));
            for sprite in &slot.emitters[0].sprites {
                let at = world.get::<Transform>(slot.parent).unwrap().transform_point(Vec3::from(to_bevy(sprite.location)));
                places.push((slot.overlay, at.x.round() as i32));
            }
        }
        places
    }
}

#[test]
fn direct_and_attached_flashes_draw_in_call_order_from_one_simulation() {
    let mut host = FlashHost::new(crate::play::Seen::Nowhere);
    host.play().set_show_flags(p2_unreal::SHOW_ACTORS);
    let calls = [
        on_weapon(1.0, ON),
        direct(40.0, ON),
        FlashCall { eye: 0.0, ..on_weapon(7.0, ON) },
        FlashCall { eye: 2.0, ..direct(50.0, ON) },
    ];
    let expected = [(Some(0), 14), (Some(1), 40), (Some(2), 24), (Some(3), 52)];
    assert_eq!(host.draw(&calls), expected);
    let emitters = host.app.world().resource::<Hud>().canvas_emitters(FLASH);
    assert_eq!(emitters[1].place, (Vector::new(40.0, 0.0, 0.0), TURNED));
    assert_eq!(emitters[3].place, (Vector::new(50.0, 0.0, 0.0), TURNED));
    for step in [0.0, FRAME] {
        assert_eq!(host.present(step), expected, "a frame that keeps the last HUD");
    }
    assert_eq!(host.draw(&[direct(40.0, ON), FlashCall { eye: 0.0, ..direct(40.0, ON) }]), [(Some(0), 40), (Some(1), 44)]);
    assert_eq!(host.draw(&[direct(30.0, ON), on_weapon(1.0, ON)]), [(Some(0), 30), (Some(1), 14)]);
}

#[test]
fn a_direct_flash_ignores_the_zone_the_frustum_and_the_hidden_actor() {
    use crate::play::Seen;
    for seen in [Seen::Nowhere, Seen::Everywhere] {
        let mut host = FlashHost::new(seen);
        let zone = ZoneCulled { zones: vec![1], min: [0.0; 3], max: [1.0; 3], only_from: None };
        let world = host.app.world_mut();
        world.entity_mut(host.parent).insert((Visibility::Hidden, zone, LayeredByZone));
        world.entity_mut(host.camera).insert((Transform::from_xyz(0.0, 0.0, -10_000.0), Projection::default()));
        for _ in 0..2 {
            assert_eq!(host.draw(&[direct(40.0, ON)]), [(Some(0), 40)], "{seen:?}");
            assert!(host.draw(&[]).is_empty(), "{seen:?}");
        }
    }
}

#[test]
fn each_flash_call_keeps_the_particle_flag_it_was_made_with() {
    use p2_render::effects::particle_frame::DrawnParticles;
    use p2_unreal::{SHOW_ACTORS, SHOW_PARTICLES};
    const EVERYTHING: u32 = SHOW_ACTORS | SHOW_PARTICLES;

    let mut host = FlashHost::new(crate::play::Seen::Everywhere);
    let mut serial = None;
    let places: [(usize, i32); 4] = [(0, 14), (1, 40), (2, 20), (3, 50)];
    for (flags, effects, drawn) in [
        (SHOW_ACTORS, [ON; 4], vec![0, 1, 2, 3]),
        (SHOW_ACTORS, [OFF, ON, OFF, ON], vec![1, 3]),
        (EVERYTHING, [OFF; 4], vec![]),
        (EVERYTHING, [OFF; 4], vec![]),
        (SHOW_ACTORS, [ON, OFF, ON, OFF], vec![0, 2]),
        (EVERYTHING, [OFF, UNSAMPLED, OFF, OFF], vec![1]),
        (SHOW_ACTORS, [UNSAMPLED, UNSAMPLED, OFF, ON], vec![3]),
        (SHOW_ACTORS, [UNSAMPLED; 4], vec![]),
        (EVERYTHING, [UNSAMPLED; 4], vec![0, 1, 2, 3]),
    ] {
        host.play().set_show_flags(flags);
        let [first, second, third, fourth] = effects.clone();
        let shown = host.draw(&[on_weapon(1.0, first), direct(40.0, second), on_weapon(7.0, third), direct(50.0, fourth)]);
        let expected: Vec<(Option<usize>, i32)> = drawn.into_iter().map(|call: usize| (Some(places[call].0), places[call].1)).collect();
        assert_eq!(shown, expected, "{effects:?}");
        let owner = &host.app.world().resource::<DrawnParticles>().actors[0];
        assert_eq!(owner.overlay, expected.first().map_or(Some(0), |&(slot, _)| slot));
        assert_eq!(owner.drawn, !expected.is_empty());
        if let Some(sprite) = owner.emitters[0].sprites.first() {
            assert_eq!(*serial.get_or_insert(sprite.serial), sprite.serial, "the simulation was restarted");
        }
    }
    assert!(host.draw(&[direct(40.0, OFF)]).is_empty());
    assert_eq!(host.draw(&[]), [(None, 99)]);
}

#[test]
fn only_particle_calls_hold_the_emitter_and_it_returns_to_the_world_after_them() {
    let icon = Some(CanvasEffect::Sprite { texture: "Icons.First".into(), style: None });
    let mut host = FlashHost::new(crate::play::Seen::Everywhere);
    let meshes = |host: &FlashHost| host.app.world().resource::<Hud>().canvas_actors.len();
    let in_world = [(None, 99)];
    for _ in 0..2 {
        assert_eq!(host.draw(&[direct(40.0, ON)]), [(Some(0), 40)]);
        assert_eq!(meshes(&host), 0);
        let draws = [((FLASH, 0), sample(&host.weapon, 1.0))].into_iter().collect();
        host.play().show_canvas(vec![marker(FLASH, 0)], draws);
        assert_eq!(host.present(FRAME), in_world);
        assert_eq!(meshes(&host), 1);
    }
    for effect in [None, icon] {
        assert_eq!(host.draw(&[direct(40.0, effect.clone())]), in_world);
        assert_eq!(host.draw(&[direct(40.0, effect.clone()), on_weapon(1.0, effect), direct(50.0, ON)]), [(Some(2), 50)]);
    }
    assert_eq!(host.draw(&[]), in_world);

    host.draw(&[direct(40.0, ON)]);
    let world = host.app.world_mut();
    world.run_system_once(|mut hud: ResMut<Hud>, mut commands: Commands| hud.leave_map(None, &mut commands)).unwrap();
    assert!(world.resource::<Hud>().canvas_emitters(FLASH).is_empty());
}

#[test]
fn an_emitter_with_another_draw_type_leaves_the_world_but_keeps_its_canvas_calls() {
    use p2_assets::EDrawType;
    const NO_DRAW_TYPE: u8 = 0;
    let mut host = FlashHost::new(crate::play::Seen::Everywhere);
    host.play().set_show_flags(p2_unreal::SHOW_ACTORS | p2_unreal::SHOW_PARTICLES);
    let set_type = |host: &mut FlashHost, draw_type: u8| {
        host.play().natives.put_word(FLASH, p2_unreal::classes::Actor::DrawType, u32::from(draw_type));
    };
    let serial = |host: &FlashHost| {
        let drawn = host.app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>();
        drawn.actors[0].emitters[0].sprites[0].serial
    };
    let in_world = [(None, 99)];
    assert_eq!(host.draw(&[]), in_world, "no native words yet");
    let first = serial(&host);
    for draw_type in [NO_DRAW_TYPE, EDrawType::Sprite as u8, EDrawType::Mesh as u8] {
        set_type(&mut host, draw_type);
        assert!(host.draw(&[]).is_empty(), "{draw_type}");
        assert!(host.draw(&[direct(40.0, None)]).is_empty(), "{draw_type}");
        assert_eq!(host.draw(&[direct(40.0, ON)]), [(Some(0), 40)], "{draw_type}");
        assert_eq!(serial(&host), first);
        assert!(host.draw(&[direct(40.0, OFF)]).is_empty(), "{draw_type}");
        assert!(host.draw(&[]).is_empty(), "{draw_type}");
        set_type(&mut host, EDrawType::Particle as u8);
        assert_eq!(host.draw(&[]), in_world, "{draw_type}");
        assert_eq!(serial(&host), first, "the simulation was restarted");
    }
}

#[test]
fn a_paused_return_to_the_world_is_culled_where_the_particles_are_drawn() {
    use p2_particles::CoordinateSystem;
    for (space, at) in [(CoordinateSystem::Relative, 99), (CoordinateSystem::Independent, 4000)] {
        for first in [99, 4000] {
            let mut host = FlashHost::new(crate::play::Seen::Everywhere);
            host.app.world_mut().resource_mut::<Particles>().set_flash_space(space);
            assert_eq!(host.draw(&[direct(4000.0, ON)]), [(Some(0), 4000)], "{space:?}");
            assert_eq!(host.present(0.0), [(Some(0), 4000)], "cache the held draw in {space:?}");
            host.play().show_canvas(Vec::new(), crate::play::CanvasDraws::default());
            for (x, step) in [(first, 0.0), (99, 0.0), (4000, 0.0), (at, 0.0), (at, FRAME)] {
                let camera = (Transform::from_xyz(x as f32, 0.0, 500.0), Projection::default());
                host.app.world_mut().entity_mut(host.camera).insert(camera);
                let expected = if x == at { vec![(None, at)] } else { Vec::new() };
                assert_eq!(host.present(step), expected, "{space:?} from {x}, first {first}, step {step}");
            }
        }
    }
}

#[test]
fn fading_a_canvas_skin_reuses_the_mesh_and_keeps_each_calls_joints() {
    use p2_render::world::scene::MaterialImages;

    let mut app = load::tests::host();
    let world = app.world_mut();
    let actor = ObjectId::from_index(1);
    let path = "Painted";
    let mesh = register_model(world, path);
    let paint = |alpha| Some(SkinMaterial::Constant { color: [255, 0, 0, alpha], two_sided: false, alpha_blend: true });
    let template = Some(SkinMaterial::Constant { color: [255; 4], two_sided: false, alpha_blend: true });
    {
        let mut spawned = world.resource_mut::<SpawnedActors>();
        let key = |skins| ModelKey::Skeletal { path: path.into(), skins };
        let mut model = spawned.spawn_models.remove(&key(Vec::new())).unwrap().unwrap();
        let SpawnModel::Skeletal { sections, .. } = &mut model else { panic!() };
        let section = SectionView::textured(Handle::default(), Some(MaterialImages { skin: Some(Default::default()), ..Default::default() }));
        sections[0] = SectionView { skin: sections[0].skin.take(), ..section };
        spawned.spawn_models.insert(key(vec![template]), Some(model));
    }
    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    let show = |world: &mut World, alpha: u8| {
        let draws = [alpha, 255 - alpha].into_iter().enumerate().map(|(call, alpha)| {
            let model = Arc::new(CanvasMesh { skins: vec![paint(alpha)], path: mesh.path.clone(), unlit: mesh.unlit, static_mesh: mesh.static_mesh });
            ((actor, call), sample(&model, f32::from(alpha)))
        }).collect();
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(vec![marker(actor, 0), marker(actor, 1)], draws);
        world.run_system_once(present_canvas_actors).unwrap();
        let mut sections: Vec<_> = world.query::<(Entity, &CanvasDrawn, &SkinnedMesh)>().iter(world)
            .map(|(entity, drawn, skin)| (drawn.0, entity, skin.joints[0])).collect();
        sections.sort_unstable_by_key(|s| s.0);
        assert_eq!(sections.len(), 2);
        assert_eq!(world.resource::<SpawnedActors>().pending(), 0);
        assert_eq!(world.resource::<SpawnedActors>().spawn_models.len(), 1);
        for &(call, _, joint) in &sections {
            let shown = world.resource::<Hud>().canvas_actors.iter().find(|item| item.call == call).unwrap();
            let value = if call == 0 { alpha } else { 255 - alpha };
            assert_eq!(shown.model.skins, [paint(value)]);
            assert_eq!(world.get::<Transform>(joint).unwrap().translation, Vec3::X * f32::from(value));
        }
        sections
    };
    let before = show(world, 55);
    assert_eq!(before, show(world, 176));
    assert_eq!(before, show(world, 15));
}

const HELD_FROM: (Vector, Rotator) = (Vector::new(300.0, -120.0, 40.0), Rotator::new(1500, 65000, 900));
const HELD_TO: (Vector, Rotator) = (Vector::new(-250.0, 80.0, -60.0), Rotator::new(63000, 700, 64500));
const HELD_AT: [Vector; 2] = [Vector::new(12.0, 3.0, -7.0), Vector::new(12.0, 6.0, -5.0)];

fn held_view((location, rotation): (Vector, Rotator)) -> p2_unreal::PlayerView {
    p2_unreal::PlayerView { actor: None, location, rotation, behind: false, interpolating: false, cutscene: false, bob_time: 0.0 }
}

fn held_item((eye, rotation): (Vector, Rotator), at: Vector) -> CanvasItem {
    CanvasItem::Actor {
        actor: WEAPON, wireframe: false, clear_z: true, fov: 90.0,
        location: eye + rotation.rotate(at), rotation, scale: [1.0; 3].into(), view: Some((eye, rotation)),
    }
}

#[test]
fn the_latest_script_draw_places_the_weapon_child_and_flash_between_reports() {
    use p2_render::effects::particle_frame::DrawnParticles;

    let part = ObjectId::from_index(3);
    let mut host = FlashHost::new(crate::play::Seen::Nowhere);
    let part_mesh = register_model(host.app.world_mut(), "Part");
    let report = |host: &mut FlashHost, view, at| {
        let children = vec![child_on(part, 0, WEAPON, "b1", 3.0), child_on(FLASH, 0, WEAPON, "b1", 3.0)];
        let weapon = CanvasDraw { children, ..sample(&host.weapon, 1.0) };
        let root = Some((WEAPON, 0));
        let child = CanvasDraw { root, ..sample(&part_mesh, 1.0) };
        let draws = [((WEAPON, 0), weapon), ((part, 0), child), ((FLASH, 0), flash_draw(root, ON))].into_iter().collect();
        host.play().next_canvas(held_view(view), vec![held_item(view, at)], draws, FRAME);
    };
    for (view, at) in [(HELD_FROM, HELD_AT[0]), (HELD_TO, HELD_AT[1]), (HELD_TO, HELD_AT[0])] {
        report(&mut host, view, at);
        let location = view.0 + view.1.rotate(at);
        let weapon_at = Vec3::from(to_bevy(location));
        let socket = Vec3::from(to_bevy(location + view.1.rotate(Vector::new(14.0, 0.0, 0.0))));
        for wait in [0.0, FRAME / 4.0, FRAME / 2.0, 0.080] {
            host.play().pass_time(wait);
            host.present(FRAME);
            let world = host.app.world_mut();
            let mut models = world.query::<(&FollowActor, &CanvasDrawn, &Transform)>();
            let [weapon, child] = [WEAPON, part].map(|actor| models.iter(world).find(|(follow, ..)| follow.actor == actor).unwrap().2.translation);
            let flash = &world.resource::<DrawnParticles>().actors[0];
            let sprite = flash.emitters[0].sprites[0].location;
            let shown = world.get::<Transform>(flash.parent).unwrap().transform_point(Vec3::from(to_bevy(sprite)));
            assert!(weapon.distance(weapon_at) < 0.01, "weapon {weapon} at {wait}");
            assert!(child.distance(socket) < 0.01, "child {child} at {wait}");
            assert!(shown.distance(socket) < 0.01, "flash {shown} at {wait}");
        }
    }
}

#[test]
fn recoil_uses_the_scripted_position_in_the_draw_camera() {
    let mut play = PlayWorld::with_actors([]);
    play.set_hud_view(held_view(HELD_TO));
    let item = held_item(HELD_TO, HELD_AT[1]);
    let CanvasItem::Actor { location, .. } = item else { panic!() };
    let placed = Vec3::from(to_bevy(location));
    let from_eye = |(location, rotation): (Vector, Rotator), at: Vec3| {
        let eye = SceneView::look_from(location, rotation, Vec3::ZERO);
        eye.rotation.inverse() * (at - eye.position)
    };
    let newest = Vec3::new(6.0, -5.0, -12.0);
    assert!(from_eye(HELD_TO, placed).distance(newest) < 0.01);

    let mut motion = Default::default();
    assert_eq!(seen_from_view(Some(&play), &item, &motion), None);
    motion.step(0.0, 10, Some((WEAPON, 400.0)), |_| true);
    let recoil = motion.offset(WEAPON).expect("the shot moves the weapon");
    let expected = recoil.transform_point3(newest);
    assert!(expected.distance(newest) > 0.1);
    let elsewhere = (Vector::new(40.0, 500.0, 90.0), Rotator::new(4000, 30000, 2000));
    for camera in [HELD_TO, elsewhere] {
        play.set_hud_view(held_view(camera));
        let seen = seen_from_view(Some(&play), &item, &motion).unwrap().transform_point3(placed);
        let shown = from_eye(camera, seen);
        assert!(shown.distance(expected) < 0.01, "{shown} instead of {expected}");
    }
}
