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
#[path = "../../p2-tests/unit/p2-handoff/canvas/slot_tests.rs"]
mod slot_tests;
