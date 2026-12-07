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

/// The mesh-space axes and position shift that give a bone the world orientation `turn` (scaled by `alpha`).
pub fn mesh_direction(mesh_to_world: &Frame, turn: [i32; 3], translation: [f32; 3], alpha: f32) -> MeshDirection {
    let turned = Frame::from_rotator(scaled_turn(turn, alpha));
    // Through the transpose, not the inverse, then renormalized: the bone keeps no scale of its own.
    let axes = turned.axes.map(|axis| Vector::from(mesh_to_world.axes.map(|column| Vector::from(column).dot(Vector::from(axis)))).safe_normal().into());
    let offset = mesh_to_world.inverse().map_or([0.0; 3], |inverse| inverse.transform_vector(translation).map(|c| c * alpha));
    MeshDirection { axes, offset }
}

pub fn direction_on(directions: &[(usize, MeshDirection)], bone: usize) -> Option<&MeshDirection> {
    // Directions apply as a bone is chained to its parent, and the root has none.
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

/// The one skeletal pose composer: the game's bone queries and the drawn skeleton both come from here.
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

/// A bone controller on the local bone: the turn scaled by its alpha, then alpha x `shift` added; an alpha of 0 or less does nothing.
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
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    #[test]
    fn child_follows_turned_root() {
        let half = std::f32::consts::FRAC_PI_4;
        let turn = [0.0, 0.0, half.sin(), half.cos()];
        let frames = bone_frames(&[0, 0], &[(turn, [0.0; 3]), ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0])], |_| 1.0, &[]);
        assert!(close(frames[1].origin, [0.0, 10.0, 0.0]), "{:?}", frames[1]);
        assert!(close(frames[1].axes[0], [0.0, 1.0, 0.0]));
    }

    #[test]
    fn turn_of_identity_is_the_rotator_matrix() {
        let turn = [3000, -12000, 7000];
        let turned = Frame::from_quat(turn_local([0.0, 0.0, 0.0, 1.0], turn), 1.0, [0.0; 3]);
        for (axis, expected) in turned.axes.iter().zip(Frame::from_rotator(turn).axes) {
            assert!(close(*axis, expected), "{turned:?}");
        }
    }

    #[test]
    fn turned_bones_move_as_the_engine_turns_them() {
        let identity = [0.0, 0.0, 0.0, 1.0];
        let quarter = [0, 16384, 0];
        let frames = bone_frames(&[0, 0], &[(turn_local(identity, quarter), [0.0; 3]), (identity, [10.0, 0.0, 0.0])], |_| 1.0, &[]);
        assert!(close(frames[1].origin, [0.0, 10.0, 0.0]), "{:?}", frames[1]);
        let frames = bone_frames(&[0, 0], &[(identity, [0.0; 3]), (turn_local(identity, quarter), [10.0, 0.0, 0.0])], |_| 1.0, &[]);
        assert!(close(frames[1].origin, [10.0, 0.0, 0.0]), "{:?}", frames[1]);
        assert!(close(frames[1].axes[0], [0.0, -1.0, 0.0]), "{:?}", frames[1]);
    }

    #[test]
    fn half_turn_angles_keep_the_old_bits() {
        for u in [i32::MIN, i32::MAX, -65536, 65535, 65536].into_iter().chain((-140_000..=140_000).step_by(37)) {
            assert_eq!((p2_math::radians(u) / 2.0).to_bits(), (u as f32 * std::f32::consts::PI / 65536.0).to_bits(), "{u}");
        }
    }

    #[test]
    fn bone_controls_turn_and_shift_the_local_bone() {
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        let bone = ([0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);
        let control = |turn_alpha: f32, shift_alpha: f32| controlled(bone, [0, 16384, 0], turn_alpha, [4.0, 0.0, -2.0], shift_alpha);
        let quarter = std::f32::consts::FRAC_PI_4;
        let eighth = std::f32::consts::FRAC_PI_8;
        let full = control(1.0, 0.0);
        assert!(near(full.0, [0.0, 0.0, quarter.sin(), quarter.cos()]), "{full:?}");
        assert_eq!(full.1, bone.1);
        let half = control(0.5, 0.0);
        assert!(near(half.0, [0.0, 0.0, eighth.sin(), eighth.cos()]), "{half:?}");
        assert_eq!(control(0.0, 0.5), (bone.0, [3.0, 2.0, 2.0]));
        assert_eq!(control(0.0, 0.0), bone);
    }

    #[test]
    fn a_direction_gives_the_bone_its_world_turn_and_the_children_follow() {
        let world = mesh_to_world(Vector::new(50.0, 0.0, 0.0), Rotator::new(0, 16384, 0), Vector::new(1.0, 1.0, 1.0), Vector::ZERO, Vector::new(2.0, 2.0, 2.0), Vector::ZERO, Rotator::ZERO);
        let turn = [2000, -8192, 0];
        let identity = [0.0, 0.0, 0.0, 1.0];
        let local = [(identity, [0.0; 3]), (turn_local(identity, [0, 5000, 0]), [10.0, 0.0, 0.0]), (identity, [5.0, 0.0, 0.0])];
        let plain = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[]);
        let frames = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[(1, mesh_direction(&world, turn, [0.0, 0.0, 3.0], 1.0))]);
        let placed = world.then(&frames[1]);
        for (axis, expected) in placed.axes.iter().zip(Frame::from_rotator(turn).axes) {
            assert!(close(axis.map(|c| c / 2.0), expected), "{placed:?}");
        }
        let unmoved = world.then(&plain[1]).origin;
        assert!(close(placed.origin, [unmoved[0], unmoved[1], unmoved[2] + 3.0]), "{placed:?}");
        assert!(close(frames[2].origin, frames[1].transform_point([5.0, 0.0, 0.0])), "{:?}", frames[2]);
        for (axis, parent) in frames[2].axes.iter().zip(frames[1].axes) {
            assert!(close(*axis, parent), "{:?}", frames[2]);
        }
        let rooted = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[(0, mesh_direction(&world, turn, [0.0; 3], 1.0))]);
        assert_eq!(rooted, plain);
    }

    #[test]
    fn mesh_to_world_turns_and_moves() {
        let frame = mesh_to_world(Vector::new(100.0, 0.0, 0.0), Rotator::new(0, 16384, 0), Vector::new(1.0, 1.0, 1.0), Vector::new(0.0, 0.0, 5.0), Vector::new(2.0, 2.0, 2.0), Vector::ZERO, Rotator::ZERO);
        assert!(close(frame.transform_point([1.0, 0.0, 0.0]), [100.0, 2.0, 5.0]), "{:?}", frame.transform_point([1.0, 0.0, 0.0]));
    }

    #[test]
    fn inverse_undoes_the_frame() {
        let frame = mesh_to_world(Vector::new(100.0, -20.0, 7.0), Rotator::new(3000, 16384, -2000), Vector::new(1.5, 1.5, 1.5), Vector::new(0.0, 0.0, 5.0), Vector::new(2.0, 2.0, 2.0), Vector::new(1.0, 2.0, 3.0), Rotator::new(0, 100, 0));
        let back = frame.inverse().unwrap().then(&frame);
        for (axis, unit) in back.axes.iter().zip(Frame::IDENTITY.axes) {
            assert!(close(*axis, unit), "{back:?}");
        }
        assert!(close(back.origin, [0.0; 3]), "{back:?}");
    }

    #[test]
    fn a_tween_goes_from_the_kept_pose_to_the_target() {
        let from = [([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])];
        let target = ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]);
        for (weight, x) in [(0.0, 0.0), (0.25, 2.5), (1.0, 10.0)] {
            let mut pose = [target];
            tween_pose(&from, &mut pose, weight);
            assert!((pose[0].1[0] - x).abs() < 1e-4, "weight {weight}: {}", pose[0].1[0]);
        }
    }

    #[test]
    fn a_tween_from_another_mesh_changes_nothing() {
        let target = ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]);
        let mut pose = [target];
        tween_pose(&[target, target], &mut pose, 0.0);
        assert_eq!(pose[0], target);
    }

    #[test]
    fn a_later_channel_keeps_untracked_bones_and_blends_from_its_blend_bone() {
        let identity = [0.0, 0.0, 0.0, 1.0];
        let half = std::f32::consts::FRAC_PI_4;
        let turned = [0.0, 0.0, half.sin(), half.cos()];
        let bind = vec![(identity, [0.0; 3]); 4];
        let parents = [0, 0, 1, 1];
        let base_sample = vec![(identity, [1.0, 0.0, 0.0]), (turned, [2.0, 0.0, 0.0]), (identity, [3.0, 0.0, 0.0]), (identity, [4.0, 0.0, 0.0])];
        let over_sample = vec![(turned, [9.0, 0.0, 0.0]), (turned, [9.0, 0.0, 0.0]), (turned, [10.0, 0.0, 0.0]), bind[3]];
        let tracks = [Some(0), Some(1), Some(2), None];
        let kept = vec![(identity, [0.0, 6.0, 0.0]); 4];
        let bones = subtree(&parents, Some(1));

        let mut old = base_sample.clone();
        let mut over = over_sample.clone();
        tween_pose(&kept, &mut over, 0.25);
        for ((over, under), track) in over.iter_mut().zip(&old).zip(&tracks) {
            if track.is_none() {
                *over = *under;
            }
        }
        blend_local(&mut old, &over, 0.5, &bones);

        let (mut local, mut posed) = (bind, base_sample.clone());
        lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &tracks, tween: None, blend: None });
        posed.clone_from(&over_sample);
        lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &tracks, tween: Some((&kept[..], 0.25)), blend: Some((0.5, &bones[..])) });
        assert_eq!(local, old);
        assert_eq!(local[0], base_sample[0], "outside the blend bone's subtree");
        assert_eq!(local[3], base_sample[3], "a bone the later channel has no track for");
        assert!((local[2].1[0] - 2.75).abs() < 1e-4 && (local[2].1[1] - 2.25).abs() < 1e-4, "{:?}", local[2]);
    }

    #[test]
    fn a_later_channel_without_a_base_blends_over_the_bind_pose() {
        let identity = [0.0, 0.0, 0.0, 1.0];
        let bind = vec![(identity, [0.0; 3]); 2];
        let (mut local, mut posed) = (bind.clone(), vec![(identity, [8.0, 0.0, 0.0]); 2]);
        lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &[Some(0), Some(1)], tween: None, blend: Some((0.25, &[false, true][..])) });
        assert_eq!(local[0], bind[0]);
        assert_eq!(local[1].1, [2.0, 0.0, 0.0]);
    }

    #[test]
    fn blending_half_way() {
        assert_eq!(channel_weight(0.8, -0.1, 0.5), 0.0);
        assert_eq!(channel_weight(0.8, 0.25, 0.5), 0.4);
        assert_eq!(channel_weight(0.8, 0.5, 0.5), 0.8);
        assert_eq!(channel_weight(0.8, -0.1, 0.0), 0.8);

        let mut base = vec![([0.0, 0.0, 0.0, 1.0], [0.0; 3])];
        let half = std::f32::consts::FRAC_PI_4;
        blend_local(&mut base, &[([0.0, 0.0, half.sin(), half.cos()], [10.0, 0.0, 0.0])], 0.5, &[true]);
        let quarter = std::f32::consts::FRAC_PI_8;
        assert!((base[0].0[2] - quarter.sin()).abs() < 1e-4 && (base[0].1[0] - 5.0).abs() < 1e-4);
    }
}
