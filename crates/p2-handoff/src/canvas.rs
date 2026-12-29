use std::sync::Arc;

use p2_math::{Rotator, Vector};

use crate::ObjectId;

#[derive(Debug, Clone, PartialEq)]
pub enum CanvasItem {
    Tile { material: Arc<str>, position: [f32; 2], size: [f32; 2], uv: [f32; 4], color: [u8; 4], style: u8 },
    Text { text: String, position: [f32; 2], scale: [f32; 2], space: f32, color: [u8; 4], font: Option<Arc<str>>, clip: Option<[f32; 4]>, underlined: Vec<usize> },
    Actor { actor: ObjectId, wireframe: bool, clear_z: bool, fov: f32, location: Vector, rotation: Rotator, scale: Vector, view: Option<(Vector, Rotator)> },
    Line { from: [f32; 2], to: [f32; 2], color: [u8; 4] },
    WorldLine { from: Vector, to: Vector, color: [u8; 4] },
    Portal { rect: [f32; 4], location: Vector, rotation: Rotator, fov: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotPlan {
    pub fov: f32,
    pub clear_z: bool,
}

pub struct ActorCall<'a> {
    pub item: &'a CanvasItem,
    pub actor: ObjectId,
    pub slot: usize,
    pub start: Option<SlotPlan>,
}

pub fn actor_calls(items: &[CanvasItem]) -> impl Iterator<Item = ActorCall<'_>> {
    let mut count = 0;
    let mut previous = None;
    items.iter().filter_map(move |item| {
        let CanvasItem::Actor { actor, clear_z, fov, .. } = *item else {
            previous = None;
            return None;
        };
        let start = (clear_z || previous != Some(fov)).then_some(SlotPlan { fov, clear_z });
        if start.is_some() {
            count += 1;
        }
        previous = Some(fov);
        Some(ActorCall { item, actor, slot: count - 1, start })
    })
}

pub fn call_slots(items: &[CanvasItem]) -> Vec<usize> {
    actor_calls(items).map(|call| call.slot).collect()
}

pub fn slot_plans(items: &[CanvasItem]) -> Vec<SlotPlan> {
    actor_calls(items).filter_map(|call| call.start).collect()
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-handoff/canvas/slot_tests.rs"]
mod slot_tests;
