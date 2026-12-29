use super::*;

fn object() -> Object {
    let mem = memory::Mem { words: vec![0; 4], ..Default::default() };
    Object::new(NameId::NONE, NameId::NONE, String::new(), None, mem)
}

fn write_float(object: &mut Object, stamp: u64, kind: Stamp, value: f32) {
    let span = Span::place(1, 0, (1, 0), 1);
    object.write(stamp, kind, span, |mem| mem.words[1] = value.to_bits());
}

#[test]
fn a_write_leaves_the_stamp_and_the_life_span_countdown_does_not() {
    let mut object = object();
    assert_eq!(object.written(), 0);
    object.mem_mut(7, Stamp::Written);
    assert_eq!((object.written(), object.drawn()), (7, 0));
    object.mem_mut_unstamped();
    assert_eq!(object.written(), 7);
    object.mem_mut(9, Stamp::Drawn);
    assert_eq!((object.written(), object.drawn()), (9, 9));
}

#[test]
fn a_drawn_write_that_leaves_the_words_moves_only_written() {
    let mut object = object();
    write_float(&mut object, 1, Stamp::Drawn, 0.0);
    assert_eq!((object.written(), object.drawn()), (1, 0));
    write_float(&mut object, 2, Stamp::Drawn, -0.0);
    assert_eq!((object.written(), object.drawn()), (2, 2));
    write_float(&mut object, 3, Stamp::Written, 5.0);
    assert_eq!((object.written(), object.drawn()), (3, 2));
    write_float(&mut object, 4, Stamp::Drawn, f32::NAN);
    write_float(&mut object, 5, Stamp::Drawn, f32::NAN);
    assert_eq!((object.written(), object.drawn()), (5, 4));
}
