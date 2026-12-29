use super::*;

fn compact(bytes: &[u8]) -> i32 {
    let mut r = Reader::new(bytes);
    let value = r.compact().unwrap();
    assert_eq!(r.pos(), bytes.len(), "consumed bytes for {bytes:02x?}");
    value
}

#[test]
fn compact_index() {
    assert_eq!(compact(&[0x00]), 0);
    assert_eq!(compact(&[0x05]), 5);
    assert_eq!(compact(&[0x81]), -1);
    assert_eq!(compact(&[0x40, 0x01]), 64);
    assert_eq!(compact(&[0xc0, 0x01]), -64);
    assert_eq!(compact(&[0x7f, 0xff, 0xff, 0xff, 0x0f]), i32::MAX);
}

#[test]
fn unpaired_surrogate_is_replaced() {
    assert_eq!(Reader::new(&[0x82, 0x00, 0xD8, 0x00, 0x00]).fstring().unwrap(), "\u{FFFD}");
}

#[test]
fn negative_count_is_invalid() {
    assert_eq!(Reader::new(&[0x05]).count().ok(), Some(5));
    assert!(Reader::new(&[0x81]).count().is_err());
}

#[test]
fn compact_index_truncated() {
    assert!(matches!(Reader::new(&[0x40]).compact(), Err(Error::Eof { offset: 1, .. })));
}

#[test]
fn fstring() {
    assert_eq!(Reader::new(b"\x05None\0").fstring().unwrap(), "None");
    assert_eq!(Reader::new(b"\x00").fstring().unwrap(), "");
    assert_eq!(Reader::new(b"\x83h\0i\0\0\0").fstring().unwrap(), "hi");
}
