use super::*;

#[test]
fn tracked_list_adds_joiners_in_order_and_drops_the_gone() {
    let id = ObjectId::from_index;
    let mut list = vec![id(1), id(4)];
    track(&mut list, &[id(6), id(7), id(8)], &[], |actor| [id(6), id(8)].contains(&actor), |actor| actor == id(4));
    assert_eq!(list, [id(1), id(6), id(8)]);
    track(&mut list, &[], &[], |_| true, |_| false);
    assert_eq!(list, [id(1), id(6), id(8)]);
}

#[test]
fn a_written_object_that_joins_later_takes_its_place_by_id() {
    let id = ObjectId::from_index;
    let mut list = vec![id(2), id(6)];
    track(&mut list, &[id(9)], &[id(4), id(6), id(9), id(5), id(4), id(1)], |actor| actor != id(5), |actor| actor == id(1));
    assert_eq!(list, [id(2), id(4), id(6), id(9)]);
}
