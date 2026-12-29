use p2_math::{Rotator, Vector};

use crate::mesh_animation::slerp;

pub type LocalBone = ([f32; 4], [f32; 3]);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub axes: [[f32; 3]; 3],
    pub origin: [f32; 3],
}

impl Frame {
    pub const IDENTITY: Self = Self { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], origin: [0.0; 3] };

    pub fn transform_vector(&self, v: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| self.axes[0][i] * v[0] + self.axes[1][i] * v[1] + self.axes[2][i] * v[2])
    }

    pub fn transform_point(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.transform_vector(p);
        [0, 1, 2].map(|i| v[i] + self.origin[i])
    }

    pub fn then(&self, inner: &Self) -> Self {
        Self { axes: inner.axes.map(|axis| self.transform_vector(axis)), origin: self.transform_point(inner.origin) }
    }

    pub fn inverse(&self) -> Option<Self> {
        let [a, b, c] = self.axes.map(Vector::from);
        let determinant = a.dot(b.cross(c));
        if determinant.abs() < 1e-12 {
            return None;
        }
        let rows = [b.cross(c), c.cross(a), a.cross(b)].map(|r| r.map(|x| x / determinant));
        let axes = [0, 1, 2].map(|column| [rows[0][column], rows[1][column], rows[2][column]]);
        let origin = Vector::from(self.origin);
        let origin = rows.map(|r| -r.dot(origin));
        Some(Self { axes, origin })
    }

    pub fn from_quat(q: [f32; 4], scale: f32, position: [f32; 3]) -> Self {
        let [x, y, z, w] = q;
        let axes = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
            [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
            [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
        ];
        Self { axes: axes.map(|a| a.map(|c| c * scale)), origin: position }
    }

    pub fn from_rotator(rotation: [i32; 3]) -> Self {
        Self { axes: Rotator::from(rotation).axes().map(<[f32; 3]>::from), origin: [0.0; 3] }
    }

    fn scale(s: [f32; 3]) -> Self {
        Self { axes: [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]]], origin: [0.0; 3] }
    }

    fn translation(t: [f32; 3]) -> Self {
        Self { origin: t, ..Self::IDENTITY }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshDirection {
    pub axes: [[f32; 3]; 3],
    pub offset: [f32; 3],
}

pub fn mesh_direction(mesh_to_world: &Frame, turn: [i32; 3], translation: [f32; 3], alpha: f32) -> MeshDirection {
    let turned = Frame::from_rotator(scaled_turn(turn, alpha));
    let axes = turned.axes.map(|axis| Vector::from(mesh_to_world.axes.map(|column| Vector::from(column).dot(Vector::from(axis)))).safe_normal().into());
    let offset = mesh_to_world.inverse().map_or([0.0; 3], |inverse| inverse.transform_vector(translation).map(|c| c * alpha));
    MeshDirection { axes, offset }
}

pub fn direction_on(directions: &[(usize, MeshDirection)], bone: usize) -> Option<&MeshDirection> {
    if bone == 0 {
        return None;
    }
    directions.iter().find_map(|(at, direction)| (*at == bone).then_some(direction))
}

pub fn bone_frames(parents: &[usize], local: &[LocalBone], scale: impl Fn(usize) -> f32, directions: &[(usize, MeshDirection)]) -> Vec<Frame> {
    let mut frames = Vec::with_capacity(local.len());
    bone_frames_into(parents, local, scale, directions, &mut frames);
    frames
}

pub fn bone_frames_into(parents: &[usize], local: &[LocalBone], scale: impl Fn(usize) -> f32, directions: &[(usize, MeshDirection)], frames: &mut Vec<Frame>) {
    frames.clear();
    for (bone, &(q, position)) in local.iter().enumerate() {
        let q = normalize(q);
        let q = if bone == 0 { q } else { [-q[0], -q[1], -q[2], q[3]] };
        let frame = Frame::from_quat(q, scale(bone), position);
        let parent = parents.get(bone).copied().filter(|&p| p < bone).and_then(|p| frames.get(p));
        let placed = parent.map_or(frame, |parent| parent.then(&frame));
        frames.push(match direction_on(directions, bone) {
            Some(direction) => Frame { axes: direction.axes, origin: [0, 1, 2].map(|i| placed.origin[i] + direction.offset[i]) },
            None => placed,
        });
    }
}

pub fn subtree(parents: &[usize], start: Option<usize>) -> Vec<bool> {
    let start = start.filter(|&s| s < parents.len()).unwrap_or(0);
    let mut inside = vec![false; parents.len()];
    for bone in 0..parents.len() {
        inside[bone] = bone == start || (parents[bone] < bone && inside[parents[bone]]);
    }
    inside
}

pub fn channel_weight(alpha: f32, frame: f32, blend_in_time: f32) -> f32 {
    if blend_in_time > 0.0 && frame < blend_in_time { alpha * frame.max(0.0) / blend_in_time } else { alpha }
}

pub fn blend_local(base: &mut [LocalBone], over: &[LocalBone], alpha: f32, bones: &[bool]) {
    let alpha = alpha.clamp(0.0, 1.0);
    for ((base, over), _) in base.iter_mut().zip(over).zip(bones).filter(|(_, inside)| **inside) {
        blend_bone(base, over, alpha);
    }
}

fn blend_bone(base: &mut LocalBone, over: &LocalBone, alpha: f32) {
    let (a, mut b) = (normalize(base.0), normalize(over.0));
    if dot(a, b) < 0.0 {
        b = b.map(|c| -c);
    }
    let rotation = slerp(a, b, alpha);
    *base = (rotation, [0, 1, 2].map(|i| base.1[i] + (over.1[i] - base.1[i]) * alpha));
}

pub struct ChannelLayer<'a> {
    pub tracks: &'a [Option<usize>],
    pub tween: Option<(&'a [LocalBone], f32)>,
    pub blend: Option<(f32, &'a [bool])>,
}

pub fn lay_channel(local: &mut Vec<LocalBone>, posed: &mut Vec<LocalBone>, channel: ChannelLayer) {
    if let Some((from, weight)) = channel.tween {
        tween_pose(from, posed, weight);
    }
    let Some((weight, bones)) = channel.blend else {
        std::mem::swap(local, posed);
        return;
    };
    for ((over, under), track) in posed.iter_mut().zip(local.iter()).zip(channel.tracks) {
        if track.is_none() {
            *over = *under;
        }
    }
    blend_local(local, posed, weight, bones);
}

pub fn tween_pose(from: &[LocalBone], pose: &mut [LocalBone], weight: f32) {
    if from.len() != pose.len() {
        return;
    }
    let weight = weight.clamp(0.0, 1.0);
    for (from, bone) in from.iter().zip(pose) {
        let mut mixed = *from;
        blend_bone(&mut mixed, bone, weight);
        *bone = mixed;
    }
}

/// Every actor but a skeletal mesh: the pre-pivot comes off in local space, before the scale and turn.
pub fn actor_to_world(location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> Frame {
    let [x, y, z] = rotation.axes();
    let (x, y, z) = (x * scale.x, y * scale.y, z * scale.z);
    let origin = location - (x * pre_pivot.x + y * pre_pivot.y + z * pre_pivot.z);
    Frame { axes: [x.into(), y.into(), z.into()], origin: origin.into() }
}

/// Skeletal meshes, with their own origin and turn: the pre-pivot is added in world space, unturned.
pub fn mesh_to_world(
    location: Vector,
    rotation: Rotator,
    scale: Vector,
    pre_pivot: Vector,
    mesh_scale: Vector,
    origin: Vector,
    rot_origin: Rotator,
) -> Frame {
    Frame::translation((location + pre_pivot).into())
        .then(&Frame::from_rotator(rotation.into()))
        .then(&Frame::from_rotator(rot_origin.into()))
        .then(&Frame::scale((scale * mesh_scale).into()))
        .then(&Frame::translation((-origin).into()))
}

pub fn turn_local(orientation: [f32; 4], turn: [i32; 3]) -> [f32; 4] {
    let [pitch, yaw, roll] = turn.map(|u| p2_math::radians(u) / 2.0);
    let about = |axis: usize, half: f32| {
        let mut q = [0.0, 0.0, 0.0, half.cos()];
        q[axis] = half.sin();
        q
    };
    multiply(multiply(multiply(about(2, yaw), about(1, -pitch)), about(0, -roll)), normalize(orientation))
}

pub fn controlled((orientation, position): LocalBone, turn: [i32; 3], turn_alpha: f32, shift: [f32; 3], shift_alpha: f32) -> LocalBone {
    let orientation = if turn_alpha > 0.0 { turn_local(orientation, scaled_turn(turn, turn_alpha)) } else { orientation };
    let position = if shift_alpha > 0.0 { [0, 1, 2].map(|i| shift_alpha * shift[i] + position[i]) } else { position };
    (orientation, position)
}

fn scaled_turn(turn: [i32; 3], alpha: f32) -> [i32; 3] {
    turn.map(|unit| (unit as f32 * alpha) as i32)
}

fn multiply(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

pub(crate) fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normalize(q: [f32; 4]) -> [f32; 4] {
    let length = dot(q, q).sqrt();
    if length < 1e-8 { [0.0, 0.0, 0.0, 1.0] } else { q.map(|c| c / length) }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-assets/pose.rs"]
mod tests;
