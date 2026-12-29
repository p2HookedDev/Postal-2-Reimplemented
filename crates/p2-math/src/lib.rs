//! Vectors use Unreal axes (X forward, Y right, Z up); rotators 65536ths of a turn (pitch, yaw, roll).

#![forbid(unsafe_code)]

mod retail_enum;
mod rng;
pub use rng::{Rng, SRand};

/// Retail converts some radians to rotation units with 65535 units per turn, not 65536.
pub const RETAIL_UNITS_PER_TURN: f32 = 65535.0;
pub const QUARTER_TURN: i32 = 16384;
pub const HEX_ROW_SPACING: f32 = 0.866_025;

#[inline]
pub fn radians(units: i32) -> f32 {
    units as f32 * std::f32::consts::TAU / 65536.0
}

#[inline]
pub fn units_rounded(radians: f32) -> i32 {
    (radians * 32768.0 / std::f32::consts::PI).round() as i32
}

#[inline]
pub fn units_truncated(radians: impl Into<f64>) -> i32 {
    let units = radians.into() * 32768.0 / std::f64::consts::PI;
    if units < -f64::from(i32::MIN) { units as i32 } else { i32::MIN }
}

/// The original masked float conversion returns the most negative integer on invalid input.
#[inline]
pub fn trunc_i32(value: f32) -> i32 {
    if value < -(i32::MIN as f32) { value as i32 } else { i32::MIN }
}

#[inline]
pub fn mul_byte_round(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 127) / 255) as u8
}

#[inline]
pub fn mul_byte_floor(a: u8, b: u8) -> u8 {
    (u16::from(a) * u16::from(b) / 255) as u8
}

#[inline]
pub fn rotate_by(axes: &[Vector; 3], v: Vector) -> Vector {
    axes[0] * v.x + axes[1] * v.y + axes[2] * v.z
}

#[inline]
pub fn unrotate_by(axes: &[Vector; 3], v: Vector) -> Vector {
    Vector::new(axes[0].dot(v), axes[1].dot(v), axes[2].dot(v))
}

#[inline]
pub fn rotator_to_quat(rotation: Rotator) -> [f32; 4] {
    matrix_to_quat(rotation.axes())
}

#[inline]
pub fn matrix_to_quat([x, y, z]: [Vector; 3]) -> [f32; 4] {
    let m = [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]];
    let trace = m[0][0] + m[1][1] + m[2][2];
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, s / 4.0]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [s / 4.0, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, s / 4.0, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, s / 4.0, (m[1][0] - m[0][1]) / s]
    }
}

#[inline]
pub fn quat_to_rotator(q: [f32; 4]) -> Rotator {
    let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|v| quat_rotate(q, v.into()));
    [units_rounded(x[2].atan2(x[0].hypot(x[1]))), units_rounded(x[1].atan2(x[0])), units_rounded((-y[2]).atan2(z[2]))].into()
}

#[inline]
fn quat_rotate([qx, qy, qz, w]: [f32; 4], v: Vector) -> Vector {
    let u = Vector::new(qx, qy, qz);
    let t = u.cross(v) * 2.0;
    let ut = u.cross(t);
    v + t * w + ut
}

pub const DISPLAY_GAMMA: f32 = 2.2;

#[inline]
pub fn display_to_linear(display: f32) -> f32 {
    display.powf(DISPLAY_GAMMA)
}

#[inline]
pub fn color_byte(unit: f32) -> u8 {
    (unit.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[inline]
pub fn turn(units: i32) -> f32 {
    radians(units & 0xffff)
}

/// Retail's sine table: 16384 steps per turn, read at (units >> 2) & 16383; the table holds sin(k · 2π / 16384) (unverified).
#[inline]
pub fn table_sin(units: i32) -> f32 {
    (f64::from((units >> 2) & 0x3fff) * std::f64::consts::TAU / 16384.0).sin() as f32
}

#[inline]
pub fn axes_at(radians: [f32; 3]) -> [Vector; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = radians.map(f32::sin_cos);
    [
        Vector::new(cp * cy, cp * sy, sp),
        Vector::new(sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp),
        Vector::new(-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp),
    ]
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    #[inline]
    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    #[inline]
    pub fn size(self) -> f32 {
        self.size_squared().sqrt()
    }

    #[inline]
    pub fn size_squared(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn safe_normal(self) -> Self {
        let squared = self.size_squared();
        if f64::from(squared) < 1e-8 { Self::ZERO } else { self * (1.0 / squared.sqrt()) }
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let squared = self.size_squared();
        if f64::from(squared) < 1e-8 { self } else { self * (1.0 / squared.sqrt()) }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        self + (other - self) * t
    }

    #[inline]
    pub fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self::new(f(self.x), f(self.y), f(self.z))
    }

    #[inline]
    pub fn mirror_by_normal(self, normal: Self) -> Self {
        self - normal * (2.0 * self.dot(normal))
    }

    /// `atan2 * 65535 / 2π` in double, truncated and not wrapped, as retail: yaw runs -32767 to 32767.
    #[inline]
    pub fn rotation(self) -> Rotator {
        let Self { x, y, z } = self;
        let units = |radians: f64| (radians * f64::from(RETAIL_UNITS_PER_TURN) / std::f64::consts::TAU) as i32;
        let horizontal = f64::from(x * x + y * y).sqrt();
        Rotator::new(units(f64::from(z).atan2(horizontal)), units(f64::from(y).atan2(f64::from(x))), 0)
    }
}

impl From<[f32; 3]> for Vector {
    #[inline]
    fn from([x, y, z]: [f32; 3]) -> Self {
        Self { x, y, z }
    }
}

impl From<Vector> for [f32; 3] {
    #[inline]
    fn from(v: Vector) -> Self {
        [v.x, v.y, v.z]
    }
}

impl std::ops::Index<usize> for Vector {
    type Output = f32;
    #[inline]
    fn index(&self, i: usize) -> &f32 {
        match i {
            0 => &self.x,
            1 => &self.y,
            2 => &self.z,
            _ => panic!("Vector index {i} out of range"),
        }
    }
}

impl std::ops::IndexMut<usize> for Vector {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut f32 {
        match i {
            0 => &mut self.x,
            1 => &mut self.y,
            2 => &mut self.z,
            _ => panic!("Vector index {i} out of range"),
        }
    }
}

impl std::ops::Add for Vector {
    type Output = Self;
    #[inline]
    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl std::ops::Sub for Vector {
    type Output = Self;
    #[inline]
    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

impl std::ops::Neg for Vector {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

impl std::ops::Mul<f32> for Vector {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}

impl std::ops::Mul for Vector {
    type Output = Self;
    #[inline]
    fn mul(self, other: Self) -> Self {
        Self::new(self.x * other.x, self.y * other.y, self.z * other.z)
    }
}

impl std::ops::Div<f32> for Vector {
    type Output = Self;
    #[inline]
    fn div(self, s: f32) -> Self {
        Self::new(self.x / s, self.y / s, self.z / s)
    }
}

impl std::ops::AddAssign for Vector {
    #[inline]
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl std::ops::SubAssign for Vector {
    #[inline]
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl std::ops::MulAssign<f32> for Vector {
    #[inline]
    fn mul_assign(&mut self, s: f32) {
        *self = *self * s;
    }
}

impl std::ops::MulAssign for Vector {
    #[inline]
    fn mul_assign(&mut self, other: Self) {
        *self = *self * other;
    }
}

impl std::ops::DivAssign<f32> for Vector {
    #[inline]
    fn div_assign(&mut self, s: f32) {
        *self = *self / s;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rotator {
    pub pitch: i32,
    pub yaw: i32,
    pub roll: i32,
}

impl Rotator {
    pub const ZERO: Self = Self::new(0, 0, 0);

    #[inline]
    pub const fn new(pitch: i32, yaw: i32, roll: i32) -> Self {
        Self { pitch, yaw, roll }
    }

    #[inline]
    pub fn axes(self) -> [Vector; 3] {
        axes_at([self.pitch, self.yaw, self.roll].map(turn))
    }

    #[inline]
    pub fn rotate(self, v: Vector) -> Vector {
        rotate_by(&self.axes(), v)
    }

    #[inline]
    pub fn unrotate(self, v: Vector) -> Vector {
        unrotate_by(&self.axes(), v)
    }

    #[inline]
    pub fn scale(self, s: f32) -> Self {
        self.map(|c| trunc_i32(c as f32 * s))
    }

    #[inline]
    pub fn vector(self) -> Vector {
        let (pitch, yaw) = (turn(self.pitch), turn(self.yaw));
        Vector::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), pitch.sin())
    }

    #[inline]
    pub fn map(self, f: impl Fn(i32) -> i32) -> Self {
        Self::new(f(self.pitch), f(self.yaw), f(self.roll))
    }
}

impl std::ops::Index<usize> for Rotator {
    type Output = i32;
    #[inline]
    fn index(&self, i: usize) -> &i32 {
        match i {
            0 => &self.pitch,
            1 => &self.yaw,
            2 => &self.roll,
            _ => panic!("Rotator index {i} out of range"),
        }
    }
}

impl std::ops::IndexMut<usize> for Rotator {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut i32 {
        match i {
            0 => &mut self.pitch,
            1 => &mut self.yaw,
            2 => &mut self.roll,
            _ => panic!("Rotator index {i} out of range"),
        }
    }
}

impl std::ops::Add for Rotator {
    type Output = Self;
    #[inline]
    fn add(self, other: Self) -> Self {
        Self::new(self.pitch.wrapping_add(other.pitch), self.yaw.wrapping_add(other.yaw), self.roll.wrapping_add(other.roll))
    }
}

impl std::ops::Sub for Rotator {
    type Output = Self;
    #[inline]
    fn sub(self, other: Self) -> Self {
        Self::new(self.pitch.wrapping_sub(other.pitch), self.yaw.wrapping_sub(other.yaw), self.roll.wrapping_sub(other.roll))
    }
}

impl From<[i32; 3]> for Rotator {
    #[inline]
    fn from([pitch, yaw, roll]: [i32; 3]) -> Self {
        Self { pitch, yaw, roll }
    }
}

impl From<Rotator> for [i32; 3] {
    #[inline]
    fn from(r: Rotator) -> Self {
        [r.pitch, r.yaw, r.roll]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Vector,
    pub max: Vector,
}

impl Bounds {
    pub const EMPTY: Self = Self { min: Vector::new(f32::MAX, f32::MAX, f32::MAX), max: Vector::new(f32::MIN, f32::MIN, f32::MIN) };

    #[inline]
    pub fn from_points(points: impl IntoIterator<Item = Vector>) -> Self {
        let mut bounds = Self::EMPTY;
        for p in points {
            bounds.grow(p);
        }
        bounds
    }

    #[inline]
    pub fn grow(&mut self, p: Vector) {
        *self = self.union(Self { min: p, max: p });
    }

    #[inline]
    pub fn union(mut self, other: Self) -> Self {
        for i in 0..3 {
            self.min[i] = self.min[i].min(other.min[i]);
            self.max[i] = self.max[i].max(other.max[i]);
        }
        self
    }

    #[inline]
    pub fn overlaps(self, other: Self) -> bool {
        (0..3).all(|i| self.min[i] <= other.max[i] && self.max[i] >= other.min[i])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub normal: Vector,
    pub d: f32,
}

impl Plane {
    #[inline]
    pub fn distance(self, p: Vector) -> f32 {
        self.normal.dot(p) - self.d
    }

    #[inline]
    pub fn flipped(self) -> Self {
        Self { normal: self.normal * -1.0, d: -self.d }
    }
}

impl From<[f32; 4]> for Plane {
    #[inline]
    fn from([x, y, z, d]: [f32; 4]) -> Self {
        Self { normal: Vector::new(x, y, z), d }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_fold_join_and_overlap() {
        let b = Bounds::from_points([Vector::new(1.0, -2.0, 3.0), Vector::new(-1.0, 4.0, 0.5)]);
        assert_eq!(b, Bounds { min: Vector::new(-1.0, -2.0, 0.5), max: Vector::new(1.0, 4.0, 3.0) });
        assert_eq!(Bounds::from_points(std::iter::empty()), Bounds::EMPTY);
        let touching = Bounds { min: Vector::new(1.0, 0.0, 0.0), max: Vector::new(3.0, 1.0, 1.0) };
        let apart = Bounds { min: Vector::new(1.5, 0.0, 0.0), max: Vector::new(3.0, 1.0, 1.0) };
        assert!(b.overlaps(touching) && touching.overlaps(b));
        assert!(!b.overlaps(apart) && !Bounds::EMPTY.overlaps(b));
        assert_eq!(b.union(apart), Bounds { min: Vector::new(-1.0, -2.0, 0.0), max: Vector::new(3.0, 4.0, 3.0) });
    }

    #[test]
    fn plane_distance_is_signed() {
        let (plane, p) = (Plane::from([0.0, 0.0, 1.0, 2.0]), Vector::new(5.0, -3.0, 5.0));
        assert_eq!((plane.distance(p), plane.flipped().distance(p)), (3.0, -3.0));
    }

    fn near(a: Vector, b: Vector) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn axes_follow_the_engine_conventions() {
        assert!(near(Rotator::new(0, 16384, 0).rotate(Vector::new(1.0, 0.0, 0.0)), Vector::new(0.0, 1.0, 0.0)));
        assert!(near(Rotator::new(16384, 0, 0).vector(), Vector::new(0.0, 0.0, 1.0)));
        assert!(near(Rotator::new(0, 0, 16384).axes()[1], Vector::new(0.0, 0.0, -1.0)));
    }

    #[test]
    fn the_sine_table_steps_every_four_units() {
        assert_eq!(table_sin(3), 0.0);
        assert_eq!(table_sin(QUARTER_TURN), 1.0);
        assert_eq!(table_sin(-QUARTER_TURN), -1.0);
        assert_eq!(table_sin(65536 + 4), table_sin(4));
    }

    #[test]
    fn rotation_truncates_and_does_not_wrap() {
        assert_eq!(Vector::new(1.0, 0.0, 0.0).rotation(), Rotator::new(0, 0, 0));
        assert_eq!(Vector::new(0.0, 1.0, 0.0).rotation(), Rotator::new(0, 16383, 0));
        assert_eq!(Vector::new(0.0, -1.0, 0.0).rotation(), Rotator::new(0, -16383, 0));
        assert_eq!(Vector::new(-1.0, 0.0, 0.0).rotation(), Rotator::new(0, 32767, 0));
        assert_eq!(Vector::new(0.0, 0.0, 1.0).rotation(), Rotator::new(16383, 0, 0));
        assert_eq!(Vector::new(0.0, 0.0, -1.0).rotation(), Rotator::new(-16383, 0, 0));
    }

    #[test]
    fn rotator_quaternion_round_trip() {
        for r in [[0, 0, 0], [0, 16384, 0], [4000, -9000, 2000], [-12000, 30000, -15000], [8192, 0, 32000]] {
            let q = rotator_to_quat(r.into());
            for v in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, -0.5, 0.8]] {
                let (a, b) = (quat_rotate(q, v.into()), Rotator::from(r).rotate(v.into()));
                assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-4), "{r:?} {v:?}: {a:?} vs {b:?}");
            }
            let back = quat_to_rotator(q);
            assert!((0..3).all(|i| (back[i] - r[i]).rem_euclid(65536).min((r[i] - back[i]).rem_euclid(65536)) <= 2), "{r:?} -> {back:?}");
        }
    }

    #[test]
    fn safe_normal_is_zero_for_tiny_vectors() {
        assert_eq!(Vector::new(5e-5, 0.0, 0.0).safe_normal(), Vector::ZERO);
        assert!(near(Vector::new(0.0, 3.0, 4.0).safe_normal(), Vector::new(0.0, 0.6, 0.8)));
        assert_eq!(Vector::new(1e-4, 0.0, 0.0).safe_normal(), Vector::ZERO);
        assert_eq!(Vector::new(5e-5, 0.0, 0.0).normalize(), Vector::new(5e-5, 0.0, 0.0));
    }

    #[test]
    fn operators_are_per_component() {
        let (a, b) = (Vector::new(1.0, -2.0, 3.5), Vector::new(0.25, 4.0, -1.0));
        assert_eq!(a + b, Vector::new(1.25, 2.0, 2.5));
        assert_eq!(a - b, Vector::new(0.75, -6.0, 4.5));
        assert_eq!(a * b, Vector::new(0.25, -8.0, -3.5));
        assert_eq!(a * 2.0, Vector::new(2.0, -4.0, 7.0));
        assert_eq!(a.dot(b), 0.25 - 8.0 - 3.5);
        assert_eq!(Vector::new(1.0, 0.0, 0.0).cross(Vector::new(0.0, 1.0, 0.0)), Vector::new(0.0, 0.0, 1.0));
        assert_eq!((a.lerp(b, 0.0), a.lerp(b, 1.0)), (a, b));
    }
}
