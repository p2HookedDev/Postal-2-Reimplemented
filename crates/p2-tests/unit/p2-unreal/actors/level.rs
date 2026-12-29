use super::attach_target;
use crate::{NameId, ObjectId, TravelUrl};
use crate::travel::TravelSource;

#[test]
fn level_order_skips_empty_and_repeated_slots_and_keeps_unlisted_actors() {
    let [a, b, c, d] = [9, 6, 8, 2].map(ObjectId);
    let exports = vec![Some(a), None, Some(b), Some(c), Some(d)];
    assert_eq!(super::level_actor_order(exports.clone(), &[]), [a, b, c, d]);
    assert_eq!(super::level_actor_order(exports, &[4, 0, -1, 2, 4, 3, 6, i32::MIN]), [c, b, a, d]);
}

#[test]
fn pending_ticks_preserve_finished_owners_when_new_actors_join() {
    let mut pending = super::PendingTicks::default();
    pending.include(&[ObjectId(0), ObjectId(63), ObjectId(64), ObjectId(1024)]);
    pending.finish(ObjectId(63));
    pending.include(&[ObjectId(65), ObjectId(1100)]);
    for id in 0..1200 {
        assert_eq!(pending.contains(ObjectId(id)), matches!(id, 0 | 64 | 65 | 1024 | 1100));
    }
    pending.0.clear();
    pending.include(&[ObjectId(1100)]);
    assert!(!pending.contains(ObjectId(64)));
}

#[test]
fn server_travel_keeps_the_level_url_and_restart_reloads_it() {
    let options = ["Game=GameTypes.GameSinglePlayer", "peer", "Name=Player"].map(String::from).to_vec();
    let current = TravelUrl { map: "suburbs-1".to_owned(), options, portal: String::new() };
    let next = |url| TravelSource::Server.browse(url, &current).unwrap();
    assert_eq!(next("suburbs-2#FromSuburbs1").text(), "suburbs-2?Game=GameTypes.GameSinglePlayer?Name=Player#FromSuburbs1");
    assert_eq!(next("?Game=Extra.Game").text(), "suburbs-1?Game=Extra.Game?Name=Player");
    assert_eq!(next("?Restart"), current);
    assert_eq!(next("suburbs-2?restart"), current);
}

#[test]
fn attach_tag_picks_the_first_tagged_actor() {
    let actors = [ObjectId(10), ObjectId(11), ObjectId(12)];
    let tags = [NameId(5), NameId(7), NameId(7)];
    assert_eq!(attach_target(NameId(7), &actors, &tags), Some(ObjectId(11)));
    assert_eq!(attach_target(NameId(9), &actors, &tags), None);
    assert_eq!(attach_target(NameId::NONE, &actors, &[NameId::NONE; 3]), None);
}
