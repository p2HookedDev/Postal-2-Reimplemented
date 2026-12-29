use p2_assets::{CombineOps, EDrawType, pose::Frame};
use p2_math::{Rotator, Vector};
use crate::{Kind, LoaderRef, ObjectId, PoseSample, Vm, classes};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawSkin {
    Material(ObjectId),
    Tinted { material: ObjectId, color: [u8; 4], two_sided: bool, alpha_blend: bool },
    Combined { material1: ObjectId, material2: ObjectId, mask: Option<ObjectId>, ops: CombineOps },
}

#[derive(PartialEq, Eq, Hash)]
pub struct CanvasModel {
    pub mesh: ObjectId,
    pub static_mesh: bool,
    pub unlit: bool,
    pub skins: Vec<Option<DrawSkin>>,
}

pub struct CanvasActorSample {
    pub actor: ObjectId,
    pub location: Vector,
    pub rotation: Rotator,
    pub glow: u8,
    pub model: Option<CanvasModel>,
    pub pre_pivot: Vector,
    pub pose: Option<Box<PoseSample>>,
    pub ragdoll: Option<Vec<Frame>>,
}

impl<L: LoaderRef> Vm<L> {
    pub fn lighting_actor(&self, actor: ObjectId) -> ObjectId {
        let mut lit = actor;
        while self.store.read_or(lit, classes::Actor::bUseLightingFromBase, false)
            && let Some(base) = self.store.read_or(lit, classes::Actor::Base, None)
        {
            lit = base;
        }
        lit
    }

    pub fn made_tint(&self, skin: ObjectId) -> Option<[u8; 4]> {
        (self.store.is_a(skin, Kind::ColorModifier) && self.is_transient_object(skin)).then(|| self.store.color_of(skin, classes::ColorModifier::Color)).flatten()
    }

    pub fn draw_skin(&self, skin: ObjectId) -> DrawSkin {
        let store = &self.store;
        if let Some(color) = self.made_tint(skin)
            && let Some(material) = store.read_or(skin, classes::Modifier::Material, None)
        {
            let two_sided = store.read_or(skin, classes::ColorModifier::RenderTwoSided, false);
            let alpha_blend = store.read_or(skin, classes::ColorModifier::AlphaBlend, false);
            return DrawSkin::Tinted { material, color, two_sided, alpha_blend };
        }
        if store.is_a(skin, Kind::Combiner) && self.is_transient_object(skin)
            && let (Some(material1), Some(material2)) = (store.read_or(skin, classes::Combiner::Material1, None), store.read_or(skin, classes::Combiner::Material2, None))
        {
            let ops = CombineOps::of_script(
                store.read_or(skin, classes::Combiner::CombineOperation, 0u8),
                store.read_or(skin, classes::Combiner::AlphaOperation, 0u8),
                store.read_or(skin, classes::Combiner::InvertMask, false),
                [store.read_or(skin, classes::Combiner::Modulate2X, false), store.read_or(skin, classes::Combiner::Modulate4X, false)],
            );
            return DrawSkin::Combined { material1, material2, mask: store.read_or(skin, classes::Combiner::Mask, None), ops };
        }
        DrawSkin::Material(skin)
    }

    fn canvas_model(&self, actor: ObjectId, lit: ObjectId) -> Option<CanvasModel> {
        let store = &self.store;
        let visible_static = self.drawn_type(actor) == Some(EDrawType::StaticMesh)
            && !(store.read_or(actor, classes::Actor::bStatic, false) && store.read_or(actor, classes::Actor::bHidden, false));
        let (mesh, static_mesh) = match store.read_or(actor, classes::Actor::StaticMesh, None) {
            Some(mesh) if visible_static => (mesh, true),
            _ => (store.read_or(actor, classes::Actor::Mesh, None)?, false),
        };
        let unlit = store.read_or(lit, classes::Actor::bUnlit, false);
        let skins = store.objects_of(actor, classes::Actor::Skins).map(|id| id.map(|id| self.draw_skin(id))).collect();
        Some(CanvasModel { mesh, static_mesh, unlit, skins })
    }

    pub(super) fn canvas_actor(&mut self, actor: ObjectId) -> CanvasActorSample {
        let lit = self.lighting_actor(actor);
        let model = self.canvas_model(actor, lit);
        let location = self.store.vector(actor, classes::Actor::Location);
        let rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
        let glow = self.store.read_or(lit, classes::Actor::AmbientGlow, 0u8);
        let pre_pivot = self.store.vector(actor, classes::Actor::PrePivot);
        let animated = model.as_ref().is_some_and(|model| !model.static_mesh);
        let pose = if animated { self.pose_sample(actor).map(Box::new) } else { None };
        let ragdoll = if animated { self.ragdoll_pose(actor) } else { None };
        CanvasActorSample { actor, location, rotation, glow, model, pre_pivot, pose, ragdoll }
    }

    pub fn take_canvas_actors(&mut self) -> Vec<CanvasActorSample> {
        std::mem::take(&mut self.media.canvas.actors)
    }
}
