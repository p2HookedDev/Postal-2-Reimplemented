use p2_math::Vector;
use crate::states::Event;
use crate::world::trace;
use crate::{ESoundOcclusion, Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const MAX_RADIUS_MULTIPLIER: f32 = 100.0;

pub(crate) struct HeardSound {
    pub(crate) sound: ObjectId,
    pub(crate) id: i32,
    /// Volume, radius as given, pitch.
    pub(crate) parameters: Vector,
    /// 0 reads as the default radius.
    pub(crate) radius: f32,
    pub(crate) attenuate: bool,
    pub(crate) allow_pause: bool,
    pub(crate) max_priority: bool,
}

impl<L: LoaderRef> Vm<L> {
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
            let args = |location| [Value::Object(Some(maker)), Value::Int(heard.id), Value::Object(Some(heard.sound)), Value::Vector(location), Value::Vector(heard.parameters), Value::Bool(heard.attenuate)];
            if player {
                if !heard.attenuate || self.can_hear_sound(listener_at, maker, at, heard.radius) {
                    self.event(controller, Event::ClientHearSound, args(at).into_iter().chain([Value::Bool(heard.allow_pause), Value::Bool(heard.max_priority)]))?;
                }
            } else if self.can_hear_sound(listener_at, maker, at, heard.radius) {
                self.event(controller, Event::AIHearSound, args(listener_at))?;
            }
        }
        Ok(())
    }

    fn can_hear_sound(&mut self, listener: Vector, maker: ObjectId, sound: Vector, radius: f32) -> bool {
        let within = |radius: f32| {
            let reach = radius * MAX_RADIUS_MULTIPLIER;
            (listener - sound).size_squared() < reach * reach
        };
        let occlusion = ESoundOcclusion::of(self, Some(maker));
        within(radius) && (self.is_audible_at(sound, listener, Some(maker), occlusion) || within(radius * self.zone_radius_multiplier(listener, sound)))
    }

    pub fn is_audible_at(&mut self, sound: Vector, listener: Vector, source: Option<ObjectId>, occlusion: ESoundOcclusion) -> bool {
        let lines_clear = |vm: &mut Self| !vm.any_hit(listener, sound, Vector::ZERO, source, trace::WORLD);
        match occlusion {
            ESoundOcclusion::Default | ESoundOcclusion::Bsp => self.fast_line_clear(listener, sound),
            ESoundOcclusion::StaticMeshes => lines_clear(self),
            ESoundOcclusion::All => self.fast_line_clear(listener, sound) && lines_clear(self),
            ESoundOcclusion::None => true,
        }
    }

    pub fn zone_radius_multiplier(&self, listener: Vector, sound: Vector) -> f32 {
        p2_collision::radius_multiplier(self.zone_hops_between(self.zone_number(listener), self.zone_number(sound)))
    }

    pub(crate) fn pawn_or_controller(&self, player: ObjectId) -> ObjectId {
        let usable = |pawn: &ObjectId| !self.store.is_deleted(*pawn) && !self.store.read_or(*pawn, classes::Actor::bPendingDelete, false);
        self.store.read_or(player, classes::Controller::Pawn, None).filter(usable).unwrap_or(player)
    }

    /// Only an empty `ViewTarget` is filled and kept; a set one is returned even when destroyed, as retail does.
    pub(crate) fn view_target(&mut self, player: ObjectId) -> ObjectId {
        if let Some(target) = self.store.read_or(player, classes::PlayerController::ViewTarget, None) {
            return target;
        }
        let target = self.pawn_or_controller(player);
        self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
        target
    }
}
