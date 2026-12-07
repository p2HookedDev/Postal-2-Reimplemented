use p2_math::Vector;

use crate::{FluidType, ObjectId};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidHit {
    pub feeder: ObjectId,
    pub kind: FluidType,
    pub at: Vector,
    pub normal: Vector,
    pub seconds: f32,
    pub quantity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersonHit {
    pub person: ObjectId,
    pub at: Vector,
    pub momentum: Vector,
    pub damage: f32,
    pub alive: bool,
    pub headshot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadLoss {
    pub person: ObjectId,
    pub head: usize,
    pub neck: usize,
}
