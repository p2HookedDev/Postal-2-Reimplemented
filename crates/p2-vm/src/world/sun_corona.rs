use p2_math::{Rotator, Vector};

use crate::actors::Encroachment;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use super::trace;
use crate::classes;

const SKY_REACH: f32 = 50_000.0;
const HALF_TURN: i32 = 32_768;
/// `LensFlare` is (Texture, Size, Dist, Sun).
const FLARE_DIST: usize = 2;
const FLARE_SUN: usize = 3;

/// The sun lies opposite the way the actor faces.
fn toward_sun(facing: Rotator) -> Vector {
    Rotator { pitch: facing.pitch + HALF_TURN, ..facing }.vector()
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn sun_corona_tick(&mut self, sun: ObjectId) -> Result<(), Error> {
        let Some(target) = self.player().and_then(|player| self.store.read_or(player, classes::PlayerController::ViewTarget, None)) else { return Ok(()) };
        let view = self.store.vector(target, classes::Actor::Location);
        let toward = toward_sun(self.store.rotator_of(sun, classes::Actor::Rotation));
        let offset = toward * self.store.read_or(sun, classes::SunCorona::SunDist, 0.0);
        let visible = self.store.read_or(sun, classes::SunCorona::bActive, false) && self.sky_seen(target, view, view + toward * SKY_REACH);
        let eye = if self.store.is_a(target, Kind::Pawn) { self.store.vector(target, classes::Pawn::WalkBob) } else { Vector::ZERO };
        let Some(Value::Array(flares)) = self.store.get(sun, classes::SunCorona::Coronas) else { return Ok(()) };
        for flare in flares {
            let Value::Struct(fields) = flare else { continue };
            let (Some(&Value::Float(dist)), Some(&Value::Object(Some(light)))) = (fields.get(FLARE_DIST), fields.get(FLARE_SUN)) else { continue };
            if self.store.is_deleted(light) {
                continue;
            }
            if visible {
                self.far_move_actor(light, view + eye + offset * dist, Encroachment::Ignored)?;
                self.set_base(light, Some(target), Vector::new(0.0, 0.0, 1.0))?;
            }
            self.store.set(light, classes::Actor::bCorona, Value::Bool(visible));
        }
        Ok(())
    }

    /// Nothing in the way, the view target itself, or the sky (a fake-backdrop BSP surface).
    fn sky_seen(&mut self, target: ObjectId, from: Vector, to: Vector) -> bool {
        match self.first_hit(from, to, Vector::ZERO, Some(target), trace::PROJ_TARGETS) {
            None => true,
            Some((Some(hit), _)) if hit == target => true,
            Some((hit @ Some(_), _)) if hit == self.level => {
                let node = self.trace_world_actor(from, to, Vector::ZERO).and_then(|(.., node)| node);
                self.world.model.as_ref().zip(node).is_some_and(|(model, node)| p2_collision::is_sky(model, node))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_lies_behind_the_facing() {
        let toward = toward_sun(Rotator { pitch: 0, yaw: 0, roll: 0 });
        assert!((toward.x + 1.0).abs() < 1e-5 && toward.y.abs() < 1e-5 && toward.z.abs() < 1e-5);
        let toward = toward_sun(Rotator { pitch: -8192, yaw: 16384, roll: 0 });
        assert!(toward.x.abs() < 1e-5 && (toward.y + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4 && (toward.z - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
    }
}
