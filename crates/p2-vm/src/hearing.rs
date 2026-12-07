use p2_math::Vector;
use crate::states::Event;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

/// A listener hears a sound out to this many times its radius.
const MAX_RADIUS_MULTIPLIER: f32 = 100.0;

pub(crate) struct HeardSound {
    pub(crate) sound: ObjectId,
    pub(crate) id: i32,
    /// Volume, radius, pitch.
    pub(crate) parameters: Vector,
    pub(crate) attenuate: bool,
    pub(crate) allow_pause: bool,
    pub(crate) max_priority: bool,
}

impl<L: LoaderRef> Vm<L> {
    /// Every player-flagged controller gets the sound: a player controller through `ClientHearSound`, an AI one through `AIHearSound`.
    pub(crate) fn hear_sound(&mut self, maker: ObjectId, heard: &HeardSound) -> Result<(), Error> {
        let at = self.store.vector(maker, classes::Actor::Location);
        for controller in self.controllers() {
            if self.store.is_deleted(controller) || !self.store.read_or(controller, classes::Controller::bIsPlayer, false) {
                continue;
            }
            let player = self.store.is_a(controller, Kind::PlayerController);
            let listener = if player { Some(self.view_target(controller)) } else { self.store.read_or(controller, classes::Controller::Pawn, None) };
            let Some(listener) = listener else { continue };
            let listener_at = self.store.vector(listener, classes::Actor::Location);
            let hears = can_hear(listener_at, at, heard.parameters.y);
            let args = |location| [Value::Object(Some(maker)), Value::Int(heard.id), Value::Object(Some(heard.sound)), Value::Vector(location), Value::Vector(heard.parameters), Value::Bool(heard.attenuate)];
            if player {
                if hears || !heard.attenuate {
                    self.event(controller, Event::ClientHearSound, args(at).into_iter().chain([Value::Bool(heard.allow_pause), Value::Bool(heard.max_priority)]))?;
                }
            } else if hears {
                self.event(controller, Event::AIHearSound, args(listener_at))?;
            }
        }
        Ok(())
    }

    /// An empty `ViewTarget` falls back to the pawn unless it is destroyed or pending delete, else to the controller.
    pub(crate) fn pawn_or_controller(&self, player: ObjectId) -> ObjectId {
        let usable = |pawn: &ObjectId| !self.store.is_deleted(*pawn) && !self.store.read_or(*pawn, classes::Actor::bPendingDelete, false);
        self.store.read_or(player, classes::Controller::Pawn, None).filter(usable).unwrap_or(player)
    }

    fn view_target(&mut self, player: ObjectId) -> ObjectId {
        if let Some(target) = self.store.read_or(player, classes::PlayerController::ViewTarget, None).filter(|&target| !self.store.is_deleted(target)) {
            return target;
        }
        let target = self.pawn_or_controller(player);
        self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
        target
    }
}

/// Retail scales the radius by a zone-pair multiplier when the sound fails an audibility test; without the zone
/// distance table that multiplier is 1, so the test cannot change the outcome and is skipped.
fn can_hear(listener: Vector, maker: Vector, radius: f32) -> bool {
    let reach = radius * MAX_RADIUS_MULTIPLIER;
    (listener - maker).size_squared() < reach * reach
}
