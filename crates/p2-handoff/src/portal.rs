use p2_math::{QUARTER_TURN, Rotator, Vector, table_sin, units_truncated, unrotate_by};

pub fn orthogonal_rotation(x: Vector, y: Vector, z: Vector) -> Rotator {
    let horizontal = f64::from(x.x * x.x + x.y * x.y).sqrt();
    let pitch = units_truncated(f64::from(x.z).atan2(horizontal));
    let yaw = units_truncated(f64::from(x.y).atan2(f64::from(x.x)));
    let right = Vector::new(-table_sin(yaw), table_sin(yaw.wrapping_add(QUARTER_TURN)), 0.0);
    let roll = units_truncated(f64::from(z.dot(right)).atan2(f64::from(y.dot(right))));
    [pitch, yaw, roll].into()
}

fn transposed([origin, x, y, z]: [Vector; 4]) -> [Vector; 4] {
    let column = |k: usize| Vector::new(x[k], y[k], z[k]);
    [-unrotate_by(&[x, y, z], origin), column(0), column(1), column(2)]
}

pub fn carry(coords: [Vector; 4], location: Vector, velocity: Vector, rotation: Rotator) -> (Vector, Vector, Rotator) {
    let [origin, axes @ ..] = coords;
    let [x, y, z] = rotation.axes().map(|axis| unrotate_by(&axes, axis));
    (unrotate_by(&axes, location - origin), unrotate_by(&axes, velocity), orthogonal_rotation(x, y, z))
}

pub fn warp(coords: [Vector; 4], location: Vector, velocity: Vector, rotation: Rotator) -> (Vector, Vector, Rotator) {
    carry(transposed(coords), location, velocity, rotation)
}

pub fn warp_view(this_side: [Vector; 4], other_side: [Vector; 4], location: Vector, rotation: Rotator) -> (Vector, Rotator) {
    let (location, _, rotation) = carry(this_side, location, Vector::ZERO, rotation);
    let (location, _, rotation) = warp(other_side, location, Vector::ZERO, rotation);
    (location, rotation)
}

pub fn warp_clip_plane(other_side: [Vector; 4], eye: Vector) -> (Vector, f32) {
    let [origin, _, _, z] = other_side;
    let normal = if (eye - origin).dot(z) > 0.0 { -z } else { z };
    (normal, normal.dot(origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(origin: [f32; 3], x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> [Vector; 4] {
        [origin.into(), x.into(), y.into(), z.into()]
    }

    fn close(a: Vector, b: [f32; 3]) -> bool {
        [0, 1, 2].iter().all(|&k| (a[k] - b[k]).abs() < 1e-3)
    }

    #[test]
    fn a_view_through_a_portal_to_itself_does_not_move() {
        let side = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let (location, rotation) = warp_view(side, side, [90.0, 5.0, 7.0].into(), Rotator::default());
        assert!(close(location, [90.0, 5.0, 7.0]), "{location:?}");
        assert!(close(rotation.axes()[0], [1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_view_is_moved_and_turned_by_the_difference_of_the_portals() {
        let here = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let there = frame([500.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let (location, rotation) = warp_view(here, there, [90.0, 0.0, 0.0].into(), Rotator::default());
        assert!(close(location, [500.0, -10.0, 0.0]), "{location:?}");
        assert!(close(rotation.axes()[0], [0.0, 1.0, 0.0]));
    }

    #[test]
    fn the_clip_plane_keeps_what_lies_beyond_the_portal_from_the_eye() {
        let side = frame([500.0, 0.0, 20.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        for (eye, beyond) in [([500.0, 0.0, 70.0_f32], [500.0, 0.0, 10.0_f32]), ([500.0, 0.0, -30.0], [500.0, 0.0, 30.0])] {
            let (normal, distance) = warp_clip_plane(side, eye.into());
            assert!(normal.dot(eye.into()) < distance);
            assert!(normal.dot(beyond.into()) > distance);
        }
    }

    fn assert_near((location, velocity, rotation): (Vector, Vector, Rotator), want: ([f32; 3], [f32; 3], [i32; 3])) {
        for (got, want) in [(location, want.0), (velocity, want.1)] {
            assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-3), "{got:?} != {want:?}");
        }
        assert!((0..3).all(|i| matches!((rotation[i] - want.2[i]) & 0xffff, 0..=2 | 0xfffe..=0xffff)), "{rotation:?} != {:?}", want.2);
    }

    fn turned_frame() -> [Vector; 4] {
        [Vector::new(100.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0)]
    }

    #[test]
    fn unwarp_measures_location_velocity_and_rotation_in_the_portal_frame() {
        let carried = carry(turned_frame(), Vector::new(100.0, 50.0, 7.0), Vector::new(0.0, 10.0, -3.0), Rotator::new(0, 16384, 0));
        assert_near(carried, ([50.0, 0.0, 7.0], [10.0, 0.0, -3.0], [0, 0, 0]));
    }

    #[test]
    fn warp_places_portal_frame_values_in_the_world() {
        let frame = [Vector::new(0.0, 0.0, 500.0), Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)];
        let carried = warp(frame, Vector::new(50.0, 0.0, 7.0), Vector::new(10.0, 0.0, -3.0), Rotator::new(0, 0, 0));
        assert_near(carried, ([50.0, 0.0, 507.0], [10.0, 0.0, -3.0], [0, 0, 0]));
        let carried = warp(turned_frame(), Vector::new(50.0, 0.0, 7.0), Vector::new(10.0, 0.0, -3.0), Rotator::new(0, 0, 0));
        assert_near(carried, ([100.0, 50.0, 7.0], [0.0, 10.0, -3.0], [0, 16384, 0]));
    }

    #[test]
    fn warp_undoes_unwarp_through_the_same_frame() {
        let (location, velocity, rotation) = (Vector::new(-30.0, 220.0, 64.0), Vector::new(5.0, -8.0, 2.0), Rotator::new(2000, -12000, 300));
        let (l, v, r) = carry(turned_frame(), location, velocity, rotation);
        assert_near(warp(turned_frame(), l, v, r), ([-30.0, 220.0, 64.0], [5.0, -8.0, 2.0], [2000, -12000, 300]));
    }
}
