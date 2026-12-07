use super::{Emitter, ParticleEmitter};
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
    fn segment(&self, time: f32, index: usize, acceleration: Vector) -> [Vector; 2] {
        // The path doubles the acceleration term (no half), as retail draws it.
        let at = |steps: f32| {
            let t = (time - steps * self.time_between_segments).max(0.0);
            self.start_location + self.start_velocity * t + acceleration * t * t
        };
        [at(index as f32), at((index + 1) as f32)]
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
}

impl Emitter {
    pub fn sparks_into(&self, index: usize, out: &mut Vec<SparkLine>) {
        out.clear();
        let Some(e) = self.emitters.get(index).filter(|e| !e.props.disabled && e.props.kind == EmitterKind::Spark) else { return };
        let world = e.to_world(self.owner);
        let (segments, acceleration) = (e.sparks.segments, e.props.acceleration);
        let step = 1.0 / segments as f32;
        for (slot, p) in e.live() {
            let Some(track) = e.sparks.tracks.get(slot) else { continue };
            out.extend((0..segments).map(|i| {
                let [from, to] = track.segment(p.time, i, acceleration);
                SparkLine { from: world(from), to: world(to), v: i as f32 * step, color: p.color }
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SparkLine, SparkTrack};
    use crate::math::Vector;
    use crate::props::{Range, RangeVector, SparkProperties};
    use crate::{Emitter, EmitterKind, EmitterProperties, EmitterSettings};

    const AT: [f32; 3] = [10.0, 20.0, 30.0];

    fn assert_near(at: Vector, expected: [f32; 3]) {
        assert!((0..3).all(|axis| (at[axis] - expected[axis]).abs() < 1e-3), "{at:?} is not {expected:?}");
    }

    fn track(velocity: [f32; 3]) -> SparkTrack {
        SparkTrack { time_between_segments: 0.1, start_location: Vector::ZERO, start_velocity: velocity.into() }
    }

    #[test]
    fn segments_open_one_per_time_between_segments() {
        let track = track([100.0, 0.0, 0.0]);
        let ends: Vec<[f32; 2]> = (0..5).map(|i| track.segment(0.25, i, Vector::ZERO).map(|end| end[0])).collect();
        let expected = [[25.0, 15.0], [15.0, 5.0], [5.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
        for (got, want) in ends.iter().zip(expected) {
            assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{ends:?}");
        }
    }

    #[test]
    fn acceleration_counts_twice_over_the_path() {
        let track = SparkTrack { time_between_segments: 0.5, ..track([0.0; 3]) };
        let [from, to] = track.segment(1.0, 0, [0.0, 0.0, -10.0].into());
        assert_near(from, [0.0, 0.0, -10.0]);
        assert_near(to, [0.0, 0.0, -2.5]);
    }

    #[test]
    fn each_live_spark_draws_its_segments_along_its_start_path() {
        let props = EmitterProperties {
            kind: EmitterKind::Spark,
            max_particles: 2,
            lifetime_range: Range::new(1.0, 1.0),
            seconds_before_inactive: 0.0,
            start_velocity_range: RangeVector { x: Range::new(50.0, 50.0), y: Range::new(0.0, 0.0), z: Range::new(0.0, 0.0) },
            acceleration: [0.0, 0.0, -20.0].into(),
            spark: SparkProperties { line_segments_range: Range::new(1.0, 3.0), time_between_segments_range: Range::new(0.05, 0.05), ..SparkProperties::default() },
            ..EmitterProperties::default()
        };
        let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
        emitter.tick(0.3, AT.into(), [0; 3].into());
        emitter.tick(0.3, AT.into(), [0; 3].into());
        let mut lines: Vec<SparkLine> = Vec::new();
        emitter.sparks_into(0, &mut lines);
        let e = &emitter.emitters[0];
        let live: Vec<_> = e.live().collect();
        assert!(!live.is_empty());
        assert_eq!(lines.len(), live.len() * 3);
        for ((slot, p), drawn) in live.iter().zip(lines.chunks(3)) {
            let track = e.sparks.tracks[*slot];
            assert!((track.time_between_segments - 0.05).abs() < 1e-6);
            for (i, line) in drawn.iter().enumerate() {
                let [from, to] = track.segment(p.time, i, [0.0, 0.0, -20.0].into());
                assert_eq!((line.from, line.to, line.color), (from, to, p.color));
                assert!((line.v - i as f32 / 3.0).abs() < 1e-6);
            }
            assert!(drawn.windows(2).all(|pair| pair[0].to == pair[1].from));
        }
    }

    #[test]
    fn other_kinds_draw_no_sparks() {
        let mut emitter = Emitter::new(EmitterSettings::default(), vec![EmitterProperties { max_particles: 1, ..EmitterProperties::default() }], 1);
        emitter.tick(0.5, AT.into(), [0; 3].into());
        let mut lines = vec![SparkLine { from: Vector::ZERO, to: Vector::ZERO, v: 0.0, color: [0; 4] }];
        emitter.sparks_into(0, &mut lines);
        assert!(lines.is_empty());
    }
}
