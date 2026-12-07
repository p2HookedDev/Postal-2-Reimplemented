use crate::{LoaderRef, ObjectId, Vm};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn phys_root_motion(&mut self, actor: ObjectId) {
        if !self.ensure_instance(actor) {
            self.set_vector(actor, classes::Actor::Velocity, [0.0; 3].into());
            self.set_vector(actor, classes::Actor::Acceleration, [0.0; 3].into());
            return;
        }
        if !self.store.flag_of(actor, classes::Actor::bJustTeleported) {
            self.set_vector(actor, classes::Actor::Velocity, [0.0; 3].into());
        }
    }
}
