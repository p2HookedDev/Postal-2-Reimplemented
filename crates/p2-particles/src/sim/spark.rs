use super::{Emitter, Owner, ParticleEmitter};
use crate::Rng;
use crate::math::Vector;
use crate::props::{EmitterKind, EmitterProperties};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SparkLine {
    pub from: Vector,
    pub to: Vector,
    pub v: f32,
    pub color: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct SparkTrack {
    time_between_segments: f32,
    start_location: Vector,
    start_velocity: Vector,
}

impl SparkTrack {
    fn at(&self, time: f32, steps: usize, acceleration: Vector) -> Vector {
        // The path doubles the acceleration term (no half), as retail draws it.
        let t = (time - steps as f32 * self.time_between_segments).max(0.0);
        self.start_location + self.start_velocity * t + acceleration * t * t
    }

    fn segment(&self, time: f32, index: usize, acceleration: Vector) -> [Vector; 2] {
        [self.at(time, index, acceleration), self.at(time, index + 1, acceleration)]
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Sparks {
    segments: usize,
    tracks: Vec<SparkTrack>,
}

impl Sparks {
    pub(super) fn new(props: &EmitterProperties, slots: usize) -> Self {
        if props.kind != EmitterKind::Spark {
            return Self::default();
        }
        Self { segments: props.spark.segments(), tracks: vec![SparkTrack::default(); slots] }
    }

    pub(super) fn points(&self, slot: usize, time: f32, acceleration: Vector) -> impl Iterator<Item = Vector> + '_ {
        self.tracks.get(slot).into_iter().flat_map(move |track| (0..=self.segments).map(move |i| track.at(time, i, acceleration)))
    }
}

impl ParticleEmitter {
    pub(super) fn spark_spawned(&mut self, index: usize, rng: &mut Rng) {
        if self.props.kind != EmitterKind::Spark {
            return;
        }
        let spark = &self.props.spark;
        // Drawn to keep the random sequence; nothing reads the time before visible.
        spark.time_before_visible_range.rand(rng);
        let time_between_segments = spark.time_between_segments_range.rand(rng);
        let (Some(p), Some(track)) = (self.particles.get(index), self.sparks.tracks.get_mut(index)) else { return };
        *track = SparkTrack { time_between_segments, start_location: p.location, start_velocity: p.velocity };
    }

    pub fn sparks_into(&self, owner: Owner, out: &mut Vec<SparkLine>) {
        out.clear();
        if self.props.disabled || self.props.kind != EmitterKind::Spark {
            return;
        }
        let world = self.to_world(owner);
        let (segments, acceleration) = (self.sparks.segments, self.props.acceleration);
        let step = 1.0 / segments as f32;
        for (slot, p) in self.live() {
            let Some(track) = self.sparks.tracks.get(slot) else { continue };
            out.extend((0..segments).map(|i| {
                let [from, to] = track.segment(p.time, i, acceleration);
                SparkLine { from: world(from), to: world(to), v: i as f32 * step, color: p.color }
            }));
        }
    }
}

impl Emitter {
    pub fn sparks_into(&self, index: usize, out: &mut Vec<SparkLine>) {
        match self.emitters.get(index) {
            Some(e) => e.sparks_into(self.owner, out),
            None => out.clear(),
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-particles/sim/spark.rs"]
mod tests;
