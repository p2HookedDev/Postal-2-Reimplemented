use crate::math::Vector;
use super::{PropertyValue, Range, RangeVector};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BeamEnd {
    #[default]
    Velocity,
    Distance,
    Offset,
    Actor,
    TraceOffset,
    OffsetAsAbsolute,
}

impl BeamEnd {
    pub(crate) const BY_INDEX: [Self; 6] = [Self::Velocity, Self::Distance, Self::Offset, Self::Actor, Self::TraceOffset, Self::OffsetAsAbsolute];
}

#[derive(Debug, Clone, PartialEq)]
pub struct BeamEndPoint {
    pub actor_tag: String,
    pub offset: RangeVector,
    pub weight: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamScale {
    pub scale: Vector,
    pub relative_length: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "independent retail switches of the beam emitter")]
pub struct BeamProperties {
    pub end_by: BeamEnd,
    pub distance_range: Range,
    pub end_points: Vec<BeamEndPoint>,
    pub u_scale: f32,
    pub v_scale: f32,
    pub rotating_sheets: i32,
    pub low_noise: RangeVector,
    pub low_points: i32,
    pub high_noise: RangeVector,
    pub high_points: i32,
    pub low_scales: Vec<BeamScale>,
    pub low_scale_repeats: f32,
    pub use_low_scale: bool,
    pub high_scales: Vec<BeamScale>,
    pub high_scale_repeats: f32,
    pub use_high_scale: bool,
    pub noise_determines_end_point: bool,
    pub use_branching: bool,
    pub branch_probability: Range,
    pub branch_emitter: Option<usize>,
    pub branch_spawn_amount: Range,
    pub linkup_lifetime: bool,
}

impl Default for BeamProperties {
    fn default() -> Self {
        let zero = RangeVector::splat(0.0, 0.0);
        Self {
            end_by: BeamEnd::Velocity,
            distance_range: Range::new(0.0, 0.0),
            end_points: Vec::new(),
            u_scale: 1.0,
            v_scale: 1.0,
            rotating_sheets: 0,
            low_noise: zero,
            low_points: 3,
            high_noise: zero,
            high_points: 10,
            low_scales: Vec::new(),
            low_scale_repeats: 0.0,
            use_low_scale: false,
            high_scales: Vec::new(),
            high_scale_repeats: 0.0,
            use_high_scale: false,
            noise_determines_end_point: false,
            use_branching: false,
            branch_probability: Range::new(0.0, 0.0),
            branch_emitter: None,
            branch_spawn_amount: Range::new(0.0, 0.0),
            linkup_lifetime: false,
        }
    }
}

impl BeamProperties {
    pub fn sheets(&self) -> usize {
        usize::try_from(self.rotating_sheets).unwrap_or(0).max(1)
    }
}

pub(super) fn beam_end_point(point: &PropertyValue) -> Option<BeamEndPoint> {
    let members = point.members();
    let offset = members.get(1).and_then(PropertyValue::range_vector)?;
    let actor_tag = members.first().and_then(PropertyValue::name).unwrap_or_default().to_owned();
    Some(BeamEndPoint { actor_tag, offset, weight: members.get(2).and_then(PropertyValue::float).unwrap_or(0.0) })
}

#[expect(clippy::unnecessary_wraps, reason = "the `read!` macro takes an `Option` from every reader")]
pub(super) fn beam_scales(keys: &PropertyValue) -> Option<Vec<BeamScale>> {
    let key = |key: &PropertyValue| {
        let members = key.members();
        let scale = members.first().and_then(PropertyValue::floats::<3>).map_or(Vector::ZERO, Vector::from);
        BeamScale { scale, relative_length: members.get(1).and_then(PropertyValue::float).unwrap_or(0.0) }
    };
    Some(keys.members().iter().map(key).collect())
}
