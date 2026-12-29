use super::class_check_pieces;

#[test]
fn class_check_splits_as_retail() {
    assert_eq!(class_check_pieces("Kumquat,Fanatic"), ["Kumquat", "Fanatic"]);
    assert_eq!(class_check_pieces("A, B"), ["A", " B"]);
    assert_eq!(class_check_pieces("A,,B"), ["A", ",B"]);
    assert_eq!(class_check_pieces(",A"), [",A"]);
    assert_eq!(class_check_pieces("A,"), ["A", ""]);
}
