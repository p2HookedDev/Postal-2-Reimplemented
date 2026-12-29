use super::*;

#[test]
fn lazy_skip_behind_the_reader_is_rejected() {
    let backwards = [0, 0, 0, 0, 0];
    assert!(skip_lazy_array(&mut Reader::new(&backwards)).is_err());
    assert!(lazy_bytes(&mut Reader::new(&backwards)).is_err());
    let empty = [5, 0, 0, 0, 0];
    assert!(lazy_bytes(&mut Reader::new(&empty)).unwrap().is_empty());
}
