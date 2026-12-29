use super::*;

const ROOT: LocalBone = ([0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);

fn lock(mode: i32) -> RootLock {
    RootLock::new(Frame { origin: [100.0, 0.0, 0.0], ..Frame::IDENTITY }, ROOT, mode)
}

#[test]
fn a_lock_starts_at_the_root_and_hands_out_moves_since_the_last_read() {
    let mut lock = lock(0);
    assert_eq!(lock.last, [101.0, 2.0, 3.0]);
    let moved = lock.root(([0.0, 0.0, 0.0, 1.0], [4.0, 2.0, 3.0])).origin;
    assert_eq!(lock.take_delta(moved), [3.0, 0.0, 0.0]);
    assert_eq!(lock.take_delta(moved), [0.0, 0.0, 0.0]);
}

#[test]
fn only_a_non_zero_mode_pins_the_root() {
    assert_eq!(lock(0).pin(), None);
    assert_eq!(lock(1).pin(), Some(ROOT.1));
}
