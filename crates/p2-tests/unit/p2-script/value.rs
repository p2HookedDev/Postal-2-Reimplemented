use super::*;

#[test]
fn types_that_take_no_bytes() {
    assert!(reads_nothing(&Type::Map));
    assert!(reads_nothing(&Type::FixedArray(Box::new(Type::Map), 3)));
    assert!(reads_nothing(&Type::FixedArray(Box::new(Type::Byte), 0)));
    assert!(!reads_nothing(&Type::Array(Box::new(Type::Map))));
    assert!(!reads_nothing(&Type::FixedArray(Box::new(Type::Byte), 3)));
    assert!(check_elements(&Type::Map, 1 << 30, 0).is_err());
    assert!(check_elements(&Type::Map, 0, 0).is_ok());
    assert!(check_elements(&Type::Byte, 1 << 30, 0).is_ok());
}
