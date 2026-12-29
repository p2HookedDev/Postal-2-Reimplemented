use super::*;
use crate::native::classes::CLASSES;


#[test]
fn every_field_of_the_header_has_exactly_one_row() {
    let mut seen: Vec<Vec<u8>> = CLASSES.iter().map(|class| vec![0; class.fields.len()]).collect();
    for (field, _) in ROWS {
        let (class, own) = field.id();
        seen[class as usize][own as usize] += 1;
    }
    for (class, counts) in CLASSES.iter().zip(&seen) {
        for (declared, &count) in class.fields.iter().zip(counts) {
            assert_eq!(count, 1, "{}.{} has {count} rows", class.name, declared.name);
        }
    }
}

#[test]
fn no_row_is_left_unread() {
    let unread: Vec<_> = ROWS.iter().filter(|(_, read)| *read == NativeRead::Unread).map(|(field, _)| field.declared().name).collect();
    assert!(unread.is_empty(), "unread rows: {unread:?}");
}
