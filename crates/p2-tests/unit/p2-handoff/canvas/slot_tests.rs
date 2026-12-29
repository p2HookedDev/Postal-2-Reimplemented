use super::{CanvasItem, SlotPlan, call_slots, slot_plans};
use crate::ObjectId;

#[test]
fn back_to_back_calls_share_a_slot() {
    let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
    let text = CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], space: 0.0, color: [0; 4], font: None, clip: None, underlined: Vec::new() };
    let items = [call(false, 0.0), call(false, 0.0), call(false, 0.0), text, call(false, 0.0), call(true, 0.0), call(false, 60.0)];
    assert_eq!(call_slots(&items), [0, 0, 0, 1, 2, 3]);
}

#[test]
fn each_slot_takes_the_fov_and_clear_z_of_its_first_call() {
    let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
    let text = || CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], space: 0.0, color: [0; 4], font: None, clip: None, underlined: Vec::new() };
    let plan = |fov: f32, clear_z: bool| SlotPlan { fov, clear_z };
    let cases = [
        (vec![call(true, 85.0)], vec![plan(85.0, true)]),
        (vec![call(true, 80.0), call(true, 85.0)], vec![plan(80.0, true), plan(85.0, true)]),
        (vec![call(true, 85.0), call(false, 85.0)], vec![plan(85.0, true)]),
        (vec![call(true, 85.0), call(false, 60.0)], vec![plan(85.0, true), plan(60.0, false)]),
        (vec![call(true, 85.0), text(), call(false, 85.0)], vec![plan(85.0, true), plan(85.0, false)]),
    ];
    for (items, plans) in cases {
        assert_eq!(slot_plans(&items), plans, "{items:?}");
    }
}
