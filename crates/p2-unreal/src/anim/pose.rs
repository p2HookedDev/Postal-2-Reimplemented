use super::*;
use p2_assets::pose::{MeshDirection, channel_weight};

pub struct PoseChannel {
    pub animation: ObjectId,
    pub sequence: NameId,
    pub frame: f32,
    pub looping: bool,
    pub tween: Option<(Arc<[LocalBone]>, f32)>,
}

pub struct PoseSample {
    pub base: Option<PoseChannel>,
    pub blends: Vec<(PoseChannel, f32, NameId)>,
    pub scales: Vec<(NameId, f32)>,
    pub controls: Vec<BoneControl>,
    pub directions: Vec<(NameId, MeshDirection)>,
    pub root_pin: Option<[f32; 3]>,
    pub vertex: Option<(NameId, f32)>,
}

impl<L: LoaderRef> Vm<L> {
    /// Retail selects the mesh instance when it draws. `pose_sample` only reads.
    pub(crate) fn drawn_pose(&mut self, actor: ObjectId) -> Option<PoseSample> {
        self.cached_instance(actor)?;
        self.pose_sample(actor)
    }

    pub fn pose_sample(&mut self, actor: ObjectId) -> Option<PoseSample> {
        let instance = self.instance(actor)?;
        let sample = |channel: &AnimChannel| {
            if channel.sequence == NameId::NONE {
                return None;
            }
            Some(PoseChannel {
                animation: *instance.linked.get(channel.animation)?,
                sequence: channel.sequence,
                frame: channel.frame.max(0.0),
                looping: channel.looping,
                tween: channel.tween().map(|(from, weight)| (Arc::clone(from), weight)),
            })
        };
        let first = instance.channels.first();
        let vertex = first.filter(|_| instance.kind == MeshKind::Vertex).map(|state| (state.sequence, state.frame.max(0.0)));
        let base = first.filter(|_| vertex.is_none()).and_then(sample);
        let blends = instance.channels.iter().skip(1).filter_map(|channel| {
            let alpha = channel_weight(channel.blend_alpha, channel.frame, channel.blend_in_time);
            if alpha > 0.0 { Some((sample(channel)?, alpha, channel.blend_bone)) } else { None }
        }).collect();
        Some(PoseSample {
            base,
            blends,
            scales: self.bone_scales(actor).collect(),
            controls: self.bone_controls(actor).cloned().collect(),
            directions: self.mesh_directions(actor),
            root_pin: self.root_pin(actor),
            vertex,
        })
    }
}
