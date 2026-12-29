use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use p2_assets::pose::Frame;
use p2_assets::{KarmaAsset, read_karma_assets};
use p2_physics::{BodyId, JointParams, PartParams, Parts};

use p2_math::Vector;
use crate::enums::EPhysics;
use crate::bones::PosedMesh;
use crate::{LoaderRef, NameId, ObjectId, Vm};

mod step;
mod natives;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/ragdoll/native_tests.rs"]
mod native_tests;
mod rig;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/ragdoll/rig_tests.rs"]
mod rig_tests;
use rig::scale_frames;
use crate::classes;

const MAX_SPEED: f32 = 20.0 * p2_physics::UNITS_PER_METER;
const CUT_SCALE: f32 = 0.01;

const MAX_JOINT_ERROR: f32 = 50.0;

#[derive(Default)]
pub(crate) struct Ragdolls {
    assets: Option<FxHashMap<String, Arc<KarmaAsset>>>,
    live: BTreeMap<ObjectId, Ragdoll>,
    kept: FxHashMap<ObjectId, (Arc<PosedMesh>, Arc<[Frame]>)>,
    frozen: FxHashMap<ObjectId, Option<(Vector, Vector)>>,
    failed: FxHashSet<ObjectId>,
    #[cfg(debug_assertions)]
    logged_impulses: u8,
}

impl Ragdolls {
    pub(crate) fn for_next_level(&mut self) -> Self {
        Self { assets: self.assets.take(), ..Default::default() }
    }

    pub(crate) fn parts(&self, actor: ObjectId) -> Option<&[BodyId]> {
        self.live.get(&actor).map(|ragdoll| ragdoll.all.as_ref())
    }

    pub(crate) fn groups(&self) -> impl Iterator<Item = (ObjectId, &[BodyId])> {
        self.live.iter().map(|(&actor, ragdoll)| (actor, ragdoll.all.as_ref()))
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = (ObjectId, BodyId)> + '_ {
        self.groups().flat_map(|(actor, parts)| parts.iter().map(move |&id| (actor, id)))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub(crate) fn bodies_older_than(&self, ticks: u32) -> impl Iterator<Item = BodyId> + '_ {
        self.live.values().filter(move |ragdoll| ragdoll.ticks >= ticks).flat_map(|ragdoll| ragdoll.all.iter().copied())
    }
}

#[derive(Clone, Copy)]
struct TrackedJoint {
    child: usize,
    parent: usize,
    at_child: Vector,
    at_parent: Vector,
}

struct Ragdoll {
    bodies: Vec<Option<BodyId>>,
    all: Arc<[BodyId]>,
    joints: Vec<TrackedJoint>,
    mesh: Arc<PosedMesh>,
    scale: f32,
    frames: Arc<[Frame]>,
    fresh: bool,
    ticks: u32,
    posed_asleep: Option<bool>,
    parts: Parts,
    scales: ResolvedScales,
    cut_refused: bool,
    root_offset: Option<(usize, Frame)>,
    last_hit: Option<(BodyId, Vector)>,
}

#[derive(Default)]
struct ResolvedScales {
    read: Vec<(NameId, u32)>,
    own: Option<Vec<f32>>,
    cut: Vec<bool>,
}

impl ResolvedScales {
    fn holds(&self, scales: &[(NameId, f32)]) -> bool {
        self.read.len() == scales.len() && self.read.iter().zip(scales).all(|(&(a, x), &(b, y))| a == b && x == y.to_bits())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corpse {
    Kept,
    Gone,
}

impl<L: LoaderRef> Vm<L> {
    pub fn ragdoll_pose(&mut self, actor: ObjectId) -> Option<Vec<Frame>> {
        let world = self.ragdoll_world_frames(actor)?;
        let mesh = self.store.read_or(actor, classes::Actor::Mesh, None).and_then(|m| self.posed_mesh(m))?;
        let to_mesh = self.mesh_to_world(actor, &mesh).inverse()?;
        Some(world.iter().map(|frame| to_mesh.then(frame)).collect())
    }

    pub(crate) fn ragdoll_world_frames(&self, actor: ObjectId) -> Option<Arc<[Frame]>> {
        let ragdolls = &self.karma.ragdolls;
        let live = ragdolls.live.get(&actor);
        let (mesh, frames) = match (live, ragdolls.kept.get(&actor)) {
            (Some(ragdoll), _) if ragdoll.fresh => return Some(ragdoll.frames.clone()),
            (Some(ragdoll), _) => (&ragdoll.mesh, &ragdoll.frames),
            (None, Some((mesh, frames))) => (mesh, frames),
            (None, None) => return None,
        };
        let scales: Vec<_> = self.bone_scales(actor).collect();
        if scales.is_empty() {
            return Some(frames.clone());
        }
        let resolved = live.filter(|ragdoll| ragdoll.scales.holds(&scales)).and_then(|ragdoll| ragdoll.scales.own.as_deref());
        let computed;
        let own: &[f32] = match resolved {
            Some(own) => own,
            None => {
                computed = self.scales_on_mesh(&scales, mesh)?;
                &computed
            }
        };
        let mut scaled = frames.to_vec();
        scale_frames(&mut scaled, own, &mesh.parents);
        Some(scaled.into())
    }

    fn scales_on_mesh(&self, scales: &[(NameId, f32)], mesh: &PosedMesh) -> Option<Vec<f32>> {
        let scales: Vec<(String, f32)> = scales.iter().map(|&(bone, scale)| (self.store.name(bone).to_ascii_lowercase(), scale)).collect();
        (!scales.is_empty()).then(|| mesh.names.iter().map(|name| scales.iter().filter(|(n, _)| n == name).map(|(_, s)| s).product()).collect())
    }

    pub(crate) fn ragdoll_box(&self, actor: ObjectId) -> Option<(Vector, Vector)> {
        let ragdolls = &self.karma.ragdolls;
        match ragdolls.live.get(&actor) {
            Some(ragdoll) => ragdoll.parts.bounds(),
            None => ragdolls.frozen.get(&actor).copied().flatten(),
        }
    }

    pub(crate) fn ragdoll_line_check(&mut self, actor: ObjectId, start: Vector, end: Vector, share: f32) -> Option<Option<p2_collision::Hit>> {
        if self.store.physics_of(actor) != Some(EPhysics::KarmaRagDoll) {
            return None;
        }
        let Some(ragdoll) = self.karma.ragdolls.live.get_mut(&actor) else { return Some(None) };
        let hit = ragdoll.parts.segment_hit(start, end).filter(|hit| hit.time <= share);
        ragdoll.last_hit = None;
        Some(hit.map(|hit| {
            let location = start + (end - start) * hit.time;
            ragdoll.last_hit = Some((hit.body, location));
            p2_collision::Hit { time: hit.time, location, normal: hit.normal }
        }))
    }

    pub(crate) fn karma_assets(&mut self) -> &FxHashMap<String, Arc<KarmaAsset>> {
        if self.karma.ragdolls.assets.is_none() {
            let phase = self.profile_start();
            let mut files: Vec<std::path::PathBuf> = self
                .loader
                .package_names()
                .filter_map(|name| self.loader.find(name))
                .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ka")))
                .map(std::path::Path::to_path_buf)
                .collect();
            files.sort_by_key(|path| path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()));
            let mut assets = FxHashMap::default();
            for path in files {
                let read = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| read_karma_assets(&text).map_err(|e| e.to_string()));
                match read {
                    Ok(list) => {
                        for asset in list {
                            assets.entry(asset.id.to_ascii_lowercase()).or_insert_with(|| Arc::new(asset));
                        }
                    }
                    Err(e) => self.diagnostics.log.push(format!("(Karma): Non-fatal error in MeFileLoad: {}: {e}", path.display())),
                }
            }
            self.karma.ragdolls.assets = Some(assets);
            self.profile_phase("load: karma assets", phase);
        }
        self.karma.ragdolls.assets.get_or_insert_default()
    }
}

struct Built {
    parts: Vec<PartParams>,
    joint_params: Vec<JointParams>,
    no_collision: Vec<[usize; 2]>,
    part_of_bone: Vec<Option<usize>>,
    joints: Vec<TrackedJoint>,
}
