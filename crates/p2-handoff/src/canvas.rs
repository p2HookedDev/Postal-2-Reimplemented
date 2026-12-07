use std::sync::Arc;

use p2_math::{Rotator, Vector};

use crate::ObjectId;

#[derive(Debug, Clone, PartialEq)]
pub enum CanvasItem {
    Tile { material: Arc<str>, position: [f32; 2], size: [f32; 2], uv: [f32; 4], color: [u8; 4], style: u8 },
    /// `clip` is the box (min x, min y, max x, max y) glyphs are cut at; `underlined` indexes the hot-key characters
    /// of `text`, each also drawn with the font's underscore under it.
    Text { text: String, position: [f32; 2], scale: [f32; 2], color: [u8; 4], font: Option<Arc<str>>, clip: Option<[f32; 4]>, underlined: Vec<usize> },
    Actor { actor: ObjectId, wireframe: bool, clear_z: bool, fov: f32, location: Vector, rotation: Rotator, scale: Vector, view: Option<(Vector, Rotator)> },
    /// In window pixels, drawn over the scene without a depth test.
    Line { from: [f32; 2], to: [f32; 2], color: [u8; 4] },
    /// The world seen from `location` into the canvas rectangle (left, top, width, height); `fov` is degrees across.
    Portal { rect: [f32; 4], location: Vector, rotation: Rotator, fov: f32 },
}

pub fn call_slots(items: &[CanvasItem]) -> Vec<usize> {
    let mut slots: Vec<usize> = Vec::new();
    let mut previous = None;
    for item in items {
        if let CanvasItem::Actor { clear_z, fov, .. } = *item {
            let slot = match slots.last() {
                Some(&last) if previous == Some(fov) && !clear_z => last,
                Some(&last) => last + 1,
                None => 0,
            };
            slots.push(slot);
            previous = Some(fov);
        } else {
            previous = None;
        }
    }
    slots
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotPlan {
    pub fov: f32,
    pub clear_z: bool,
}

pub fn slot_plans(items: &[CanvasItem]) -> Vec<SlotPlan> {
    let calls = items.iter().filter_map(|item| match *item {
        CanvasItem::Actor { clear_z, fov, .. } => Some(SlotPlan { fov, clear_z }),
        _ => None,
    });
    let mut plans = Vec::new();
    for (plan, slot) in calls.zip(call_slots(items)) {
        if slot == plans.len() {
            plans.push(plan);
        }
    }
    plans
}

#[cfg(test)]
mod slot_tests {
    use super::{CanvasItem, SlotPlan, call_slots, slot_plans};
    use crate::ObjectId;

    #[test]
    fn back_to_back_calls_share_a_slot() {
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
        let text = CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None, clip: None, underlined: Vec::new() };
        let items = [call(false, 0.0), call(false, 0.0), call(false, 0.0), text, call(false, 0.0), call(true, 0.0), call(false, 60.0)];
        assert_eq!(call_slots(&items), [0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn each_slot_takes_the_fov_and_clear_z_of_its_first_call() {
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
        let text = || CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None, clip: None, underlined: Vec::new() };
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
}
