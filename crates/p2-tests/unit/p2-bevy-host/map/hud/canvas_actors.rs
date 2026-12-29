use super::*;

#[test]
fn pending_model_keeps_the_old_call_until_ready_or_failed() {
    use std::task::Poll::{Pending, Ready};
    let actor = ObjectId::from_index(1);
    let mut world = bevy::prelude::World::new();
    let [first, second, replacement] = std::array::from_fn(|_| world.spawn_empty().id());
    let mut shown = vec![
        CanvasActor { actor, call: 0, entity: first, slot: Some(0), restyled: true },
        CanvasActor { actor, call: 1, entity: second, slot: Some(1), restyled: true },
    ];
    assert_eq!(replace_canvas_call(&mut shown, Some(1), actor, 1, 2, Pending), None);
    assert!(shown[1].restyled && shown[1].entity == second);
    assert_eq!(replace_canvas_call(&mut shown, Some(1), actor, 1, 2, Ready(Some(replacement))), Some(second));
    assert!(!shown[1].restyled && shown[1].entity == replacement && shown[1].slot == Some(2));
    assert_eq!(replace_canvas_call(&mut shown, Some(0), actor, 0, 0, Ready(None)), Some(first));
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
