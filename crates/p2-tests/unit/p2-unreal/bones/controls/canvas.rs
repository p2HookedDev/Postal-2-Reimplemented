use super::*;
use crate::Value::{Array, Bool};

#[test]
fn nested_canvas_parts_obey_the_viewer_and_sample_inherited_lighting_once_per_draw() {
    let Rig { mut vm, actor, mesh } = Rig::with_fields("canvas-nested", |p, class, _| {
        for field in ["Base", "Owner", "Viewport", "Actor"] {
            p.property(class, field, Ty::Object, 0);
        }
        for field in ["bOwnerNoSee", "bOnlyOwnerSee", "bUseLightingFromBase", "bUnlit", "bBehindView"] {
            p.property(class, field, Ty::Bool, 0);
        }
        p.property(class, "AmbientGlow", Ty::Byte, 0);
        p.property(class, "AttachmentBone", Ty::Name, 0);
        p.array_property(class, "Attached", Ty::Object, 0);
    });
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let [viewer, part, tip, canvas, viewport] = [(); 5].map(|()| vm.new_object(class, None));
    assert!(vm.store.set(canvas, crate::classes::Canvas::Viewport, Object(Some(viewport))));
    let socket = vm.intern(SOCKET);
    for (base, child) in [(actor, part), (part, tip), (tip, actor)] {
        assert!(vm.store.set(base, Actor::Attached, Array(vec![Object(Some(child)); 2])));
        assert!(vm.store.set(child, Actor::Base, Object(Some(base))));
        assert!(vm.store.set(child, Actor::AttachmentBone, Name(socket)));
        assert!(vm.store.set(child, Actor::Mesh, Object(Some(mesh))));
        assert!(vm.store.set(child, Actor::DrawType, Value::Byte(p2_assets::EDrawType::Mesh as u8)));
        assert!(vm.store.set(child, Actor::Owner, Object(Some(viewer))));
    }
    assert!(vm.store.set(part, Actor::bOnlyOwnerSee, Bool(true)));
    assert!(vm.store.set(part, Actor::AmbientGlow, Value::Byte(35)));
    assert!(vm.store.set(part, Actor::bUnlit, Bool(true)));
    assert!(vm.store.set(tip, Actor::bOwnerNoSee, Bool(true)));
    assert!(vm.store.set(tip, Actor::bUseLightingFromBase, Bool(true)));
    assert!(vm.store.set(tip, Actor::DrawScale, Float(2.0)));
    assert!(vm.store.set(tip, Actor::DrawScale3D, Vector([1.0, -2.0, 3.0].into())));
    for (eye, behind) in [(None, false), (Some(viewer), false), (Some(viewer), true)] {
        assert!(vm.store.set(viewport, crate::classes::Player::Actor, Object(eye)));
        assert!(vm.store.set(viewer, crate::classes::PlayerController::bBehindView, Bool(behind)));
        vm.call_native("DrawActor", Some(canvas), &mut [Object(Some(actor))]).unwrap();
    }
    assert!(vm.store.set(tip, Actor::bUseLightingFromBase, Bool(false)));
    let samples = vm.take_canvas_actors();
    assert_eq!(samples.iter().map(|sample| sample.actor).collect::<Vec<_>>(), [actor, actor, part, actor, part, tip]);
    let last = &samples[5];
    assert_eq!(last.parent.as_ref().unwrap().index, 4);
    assert_eq!(last.scale, [2.0, -4.0, 6.0].into());
    assert_eq!(last.glow, 35);
    assert!(last.model.as_ref().unwrap().unlit);
}

#[test]
fn canvas_captures_visible_attachments_when_the_base_is_drawn() {
    let Rig { mut vm, actor, mesh } = Rig::with_fields("canvas-children", |p, class, vector| {
        p.property(class, "Base", Ty::Object, 0);
        p.property(class, "AttachmentBone", Ty::Name, 0);
        p.property(class, "RelativeLocation", Ty::Struct(vector), 0);
        p.property(class, "bHidden", Ty::Bool, 0);
        p.array_property(class, "Attached", Ty::Object, 0);
    });
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let child = vm.new_object(class, None);
    let canvas = vm.stub("Fixture.Display", "Canvas");
    let [socket, missing, tip] = [SOCKET, MISSING, TIP].map(|name| vm.intern(name));
    assert!(vm.store.set(actor, Actor::bHidden, Bool(true)));
    assert!(vm.store.set(actor, Actor::Attached, Array(vec![Object(Some(child))])));
    assert!(vm.store.set(child, Actor::Base, Object(Some(actor))));
    assert!(vm.store.set(child, Actor::Mesh, Object(Some(mesh))));
    for (bone, hidden, x) in [(socket, false, 1.0), (missing, false, 2.0), (socket, true, 3.0), (tip, false, 4.0)] {
        assert!(vm.store.set(child, Actor::AttachmentBone, Name(bone)));
        assert!(vm.store.set(child, Actor::bHidden, Bool(hidden)));
        assert!(vm.store.set(child, Actor::RelativeLocation, Vector([x, 0.0, 0.0].into())));
        vm.call_native("DrawActor", Some(canvas), &mut [Object(Some(actor))]).unwrap();
    }
    assert!(vm.store.set(actor, Actor::Attached, Array(vec![])));
    let samples = vm.take_canvas_actors();
    assert_eq!(samples.iter().map(|sample| sample.actor).collect::<Vec<_>>(), [actor, child, actor, actor, actor, child]);
    for (sample, base, bone, x) in [(1, 0, socket, 1.0), (5, 4, tip, 4.0)] {
        let parent = samples[sample].parent.as_ref().unwrap();
        assert_eq!((parent.index, parent.bone, parent.relative_location.x), (base, bone, x));
    }
}
