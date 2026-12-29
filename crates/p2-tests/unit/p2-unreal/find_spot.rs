use super::*;

struct Fake {
    floor: f32,
    wall: [f32; 2],
}

impl WorldQuery for Fake {
    fn encroached(&mut self, l: Vector, e: Vector) -> bool {
        l.z - e.z < self.floor || l.x + e.x > self.wall[0] || l.y + e.y > self.wall[1]
    }

    fn trace(&mut self, s: Vector, end: Vector, e: Vector) -> Option<Hit> {
        let (a, b) = (s.z - e.z - self.floor, end.z - e.z - self.floor);
        (a >= 0.0 && b < 0.0).then(|| {
            let time = a / (a - b);
            Hit { time, location: s.lerp(end, time), normal: Vector::new(0.0, 0.0, 1.0) }
        })
    }
}

const OPEN: [f32; 2] = [f32::INFINITY, f32::INFINITY];
const EXTENT: Vector = Vector::new(10.0, 10.0, 25.0);

fn near(a: Vector, b: Vector) -> bool {
    (a - b).size() < 1e-3
}

#[test]
fn a_free_spot_is_kept() {
    let mut at = Vector::new(0.0, 0.0, 100.0);
    assert!(find_spot(&mut Fake { floor: 0.0, wall: OPEN }, EXTENT, &mut at));
    assert_eq!(at, Vector::new(0.0, 0.0, 100.0));
}

#[test]
fn a_zero_extent_in_solid_fails() {
    let mut at = Vector::new(0.0, 0.0, -5.0);
    assert!(!find_spot(&mut Fake { floor: 0.0, wall: OPEN }, Vector::ZERO, &mut at));
}

#[test]
fn a_box_sunk_in_the_floor_is_lifted_by_the_slice() {
    let mut at = Vector::new(0.0, 0.0, 20.0);
    assert!(find_spot(&mut Fake { floor: 0.0, wall: OPEN }, EXTENT, &mut at));
    assert!(near(at, Vector::new(0.0, 0.0, 27.0)), "{at:?}");
}

#[test]
fn two_clear_corners_shift_away_from_a_wall() {
    let mut at = Vector::new(0.0, 0.0, 40.0);
    assert!(find_spot(&mut Fake { floor: 0.0, wall: [5.0, f32::INFINITY] }, EXTENT, &mut at));
    assert!(near(at, Vector::new(-12.1, 0.0, 40.0)), "{at:?}");
}

#[test]
fn one_clear_corner_doubles_its_shift() {
    let mut at = Vector::new(0.0, 0.0, 40.0);
    assert!(find_spot(&mut Fake { floor: 0.0, wall: [5.0, 5.0] }, EXTENT, &mut at));
    assert!(near(at, Vector::new(-12.1, -12.1, 40.0)), "{at:?}");
}

#[test]
fn no_clear_corner_fails() {
    let mut at = Vector::new(0.0, 0.0, 0.0);
    assert!(!find_spot(&mut Fake { floor: 100.0, wall: OPEN }, EXTENT, &mut at));
}

#[test]
fn the_lowering_slice_paths_raise_by_the_trace_up() {
    let mut at = Vector::new(0.0, 0.0, 60.0);
    let mut blocked = false;
    assert!(check_slice(&mut Fake { floor: 0.0, wall: OPEN }, EXTENT, &mut at, &mut blocked));
    assert!(!blocked);
    assert!(near(at, Vector::new(0.0, 0.0, 60.0)), "{at:?}");
    let mut at = Vector::new(0.0, 0.0, 40.0);
    assert!(check_slice(&mut Fake { floor: 0.0, wall: OPEN }, EXTENT, &mut at, &mut blocked));
    assert!(near(at, Vector::new(0.0, 0.0, 52.0)), "{at:?}");
}
