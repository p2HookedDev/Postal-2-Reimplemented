use crate::{LoaderRef, ObjectId, Vm};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn phys_root_motion(&mut self, actor: ObjectId) {
        if self.requested_skeleton(actor).is_none() {
            self.store.set_vector(actor, classes::Actor::Velocity, [0.0; 3].into());
            self.store.set_vector(actor, classes::Actor::Acceleration, [0.0; 3].into());
            return;
        }
        if !self.store.read_or(actor, classes::Actor::bJustTeleported, false) {
            self.store.set_vector(actor, classes::Actor::Velocity, [0.0; 3].into());
        }
    }
}
