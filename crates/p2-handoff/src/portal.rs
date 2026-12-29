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
#[path = "../../p2-tests/unit/p2-handoff/portal.rs"]
mod tests;
