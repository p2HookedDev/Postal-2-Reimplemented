use super::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;
use bevy::math::Quat;
use crate::play::{ActorPose, CanvasMesh};
use p2_render::world::scene::Skin;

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
    CanvasDraw { place, model: Some(Arc::clone(model)), pre_pivot: Default::default(), pose: Some(Box::new(pose)), ragdoll: None }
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

fn marker(actor: ObjectId, step: i32) -> CanvasItem {
    let x = step as f32;
    CanvasItem::Actor {
        actor, wireframe: false, clear_z: false, fov: 90.0,
        location: [x, 0.0, 0.0].into(), rotation: [0, 0, step].into(), scale: [1.0 + x; 3].into(),
        view: Some(([0.0, x, 0.0].into(), [0, step, 0].into())),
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
    let tick = weapon.mesh_matrix([9.0, 4.0, 2.0].into(), [0, 16384, 0].into()).unwrap();
    let drawn = weapon.mesh_matrix([20.0, 3.0, -7.0].into(), [4096, 0, 8192].into()).unwrap();
    let bone = Mat4::from_rotation_translation(Quat::from_rotation_z(0.35), Vec3::new(4.0, -1.0, 3.0));
    let camera = Mat4::from_rotation_translation(Quat::from_rotation_y(0.5), Vec3::new(0.0, 7.0, -3.0));
    for view in [None, Some(camera)] {
        let moved = attachment_move(tick, drawn, view).unwrap();
        let actual = crate::animation::attached_transform(&child, moved * (tick * bone));
        let expected = seen_from_call(view, crate::animation::attached_transform(&child, drawn * bone));
        assert!(actual.to_matrix().abs_diff_eq(expected.to_matrix(), 0.0001), "{actual:?} {expected:?}");
    }
    let collapsed = Mat4::from_scale(Vec3::new(0.0, 1.0, 1.0));
    assert!(attachment_move(collapsed, drawn, None).is_none());
    assert!(attachment_move(tick, collapsed, None).is_none());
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
        actor, call, entity, slot: Some(slot), model: Arc::clone(&model), pose: None, vertex: None, pre_pivot: Default::default(), mirrored: false,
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
