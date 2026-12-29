use super::*;

#[test]
fn a_stirred_actor_is_no_longer_known_to_rest() {
    let mut states = States::default();
    let actor = ObjectId(7);
    assert_eq!(states.rested_at(actor), None);
    states.set_rested(actor, None);
    assert_eq!(states.rested_at(actor), None);
    states.set_rested(actor, Some(0));
    assert_eq!(states.rested_at(actor), Some(0));
    states.set_rested(actor, Some(12));
    assert_eq!(states.rested_at(actor), Some(12));
    assert!(states.of_mut(actor).is_none());
    assert_eq!(states.rested_at(actor), None);
    states.set_rested(actor, Some(12));
    states.leave(actor);
    assert_eq!(states.rested_at(actor), None);
}
