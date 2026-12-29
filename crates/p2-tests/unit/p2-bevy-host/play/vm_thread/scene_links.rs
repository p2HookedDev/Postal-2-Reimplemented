use super::*;

#[test]
fn a_value_goes_out_again_only_once_it_changes() {
    let mut sent = None;
    assert_eq!(changed(&mut sent, Some(3)), Some(Some(3)));
    assert_eq!(changed(&mut sent, Some(3)), None);
    assert_eq!(changed(&mut sent, Some(5)), Some(Some(5)));
    let mut links = Vec::new();
    assert_eq!(changed(&mut links, vec![1u8]), Some(vec![1]));
    assert_eq!(changed(&mut links, vec![1u8]), None);
    assert_eq!(changed(&mut links, Vec::new()), Some(Vec::new()));
}
