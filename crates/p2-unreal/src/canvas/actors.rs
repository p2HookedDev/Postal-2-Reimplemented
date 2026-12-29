use p2_assets::{CombineOps, EDrawType, pose::Frame};
use p2_math::{Rotator, Vector, mul_byte_round};
use p2_package::{PackageId, import_path};
use p2_script::{PropertyValue, StoredValue, read_properties};
use crate::{ERenderStyle, Error, Kind, LoaderRef, NameId, ObjectId, PoseSample, Value, Vm, classes};
use crate::native::{Field, Untyped};
use crate::show::{SHOW_ACTORS, SHOW_CULLED, SHOW_FLUID, SHOW_PARTICLES, SHOW_STATIC_MESHES, show_bit_on};

const INTERPOLATION_POINT: &str = "InterpolationPoint";
const COLOR_MEMBERS: [&str; 4] = ["R", "G", "B", "A"];
const CONSTANT_COLOR: &[Field<Untyped>] = &[classes::ConstantColor::Color.erase()];
const COLOR_MODIFIER: &[Field<Untyped>] = &[
    classes::Modifier::Material.erase(),
    classes::ColorModifier::Color.erase(),
    classes::ColorModifier::RenderTwoSided.erase(),
    classes::ColorModifier::AlphaBlend.erase(),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawSkin {
    Material(ObjectId),
    Constant { color: [u8; 4], two_sided: bool, alpha_blend: bool },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasEffect {
    Sprite { texture: ObjectId, style: Option<ERenderStyle> },
    Particle { shown: Option<bool> },
}

pub struct CanvasParent {
    pub index: usize,
    pub bone: NameId,
    pub relative_location: Vector,
    pub relative_rotation: Rotator,
}

#[derive(Clone, Copy)]
pub(super) struct CanvasScene {
    pub(super) viewer: Option<ObjectId>,
    pub(super) controller: Option<ObjectId>,
    pub(super) behind: bool,
    pub(super) sprites_shown: bool,
    pub(super) show_flags: Option<u32>,
}

pub struct CanvasActorSample {
    pub parent: Option<CanvasParent>,
    pub scale: Vector,
    pub actor: ObjectId,
    pub location: Vector,
    pub rotation: Rotator,
    pub glow: u8,
    pub model: Option<CanvasModel>,
    pub effect: Option<CanvasEffect>,
    pub pre_pivot: Vector,
    pub pose: Option<Box<PoseSample>>,
    pub ragdoll: Option<Vec<Frame>>,
}

impl<L: LoaderRef> Vm<L> {
    pub fn lighting_actor(&self, actor: ObjectId) -> ObjectId {
        std::iter::successors(Some(actor), |&lit| {
            if !self.store.read_or(lit, classes::Actor::bUseLightingFromBase, false) {
                return None;
            }
            self.store.read_or(lit, classes::Actor::Base, None)
        }).take(self.store.objects.len()).last().unwrap_or(actor)
    }

    fn stored_values(&self, object: ObjectId) -> Option<(PackageId, Vec<PropertyValue>)> {
        let (package, export) = self.export_of(object)?;
        let loaded = self.loader.package(package);
        let class = self.store.class(self.store.object(object).class?);
        let mut reader = loaded.package.export_reader(&loaded.data, loaded.package.exports.get(export)?).ok()?;
        Some((package, read_properties(&loaded.package, &mut reader, &class.layout).ok()?.values))
    }

    fn is_stored_reference(&self, held: Option<ObjectId>, package: PackageId, reference: i32) -> bool {
        let Some(held) = held else { return reference == 0 };
        match self.loader.loaded_export(package, reference) {
            Some(stored) => self.export_of(held) == Some(stored),
            None => reference < 0 && import_path(&self.loader.package(package).package, reference.unsigned_abs() as usize - 1).eq_ignore_ascii_case(&self.store.object(held).path),
        }
    }

    fn is_as_stored(&self, material: ObjectId) -> bool {
        let store = &self.store;
        let properties = if store.is_a(material, Kind::ConstantColor) {
            CONSTANT_COLOR
        } else if store.is_a(material, Kind::ColorModifier) {
            COLOR_MODIFIER
        } else {
            return true;
        };
        if self.is_transient_object(material) {
            return false;
        }
        let Some((class, (package, stored))) = store.object(material).class.zip(self.stored_values(material)) else { return false };
        properties.iter().all(|&property| {
            let live = store.get(material, property);
            match stored.iter().find(|value| value.name.eq_ignore_ascii_case(property.declared().name)).map(|value| &value.value) {
                Some(&StoredValue::Bool(value)) => live == Some(Value::Bool(value)),
                Some(&StoredValue::Object(reference)) => matches!(live, Some(Value::Object(held)) if self.is_stored_reference(held, package, reference)),
                Some(StoredValue::Struct(members)) => {
                    let byte = |name: &str| members.values.iter().find_map(|member| match member.value {
                        StoredValue::Byte(byte) if member.name.eq_ignore_ascii_case(name) => Some(byte),
                        _ => None,
                    });
                    store.color_of(material, property) == Some(COLOR_MEMBERS.map(|name| byte(name).unwrap_or(0)))
                }
                _ => live == store.default_value(class, property),
            }
        })
    }

    pub fn skin_chain(&self, skin: ObjectId) -> impl Iterator<Item = ObjectId> {
        std::iter::successors(Some(skin), move |&material| {
            self.store.is_a(material, Kind::ColorModifier).then(|| self.store.read_or(material, classes::Modifier::Material, None)).flatten()
        }).take(p2_assets::MAX_MATERIAL_DEPTH)
    }

    fn painted_skin(&self, skin: ObjectId) -> Option<DrawSkin> {
        let store = &self.store;
        let tinted = |outer: [u8; 4], own: [u8; 4]| std::array::from_fn(|i| mul_byte_round(outer[i], own[i]));
        let (mut color, mut two_sided, mut alpha_blend) = ([255; 4], false, false);
        for material in self.skin_chain(skin) {
            if store.is_a(material, Kind::ConstantColor) {
                let own = store.color_of(material, classes::ConstantColor::Color)?;
                return Some(DrawSkin::Constant { color: tinted(color, own), two_sided, alpha_blend });
            }
            if !store.is_a(material, Kind::ColorModifier) || store.read_or(material, classes::Modifier::Material, None::<ObjectId>).is_none() {
                // A material a script made has no path to draw from.
                return (material != skin && !self.is_transient_object(material)).then_some(DrawSkin::Tinted { material, color, two_sided, alpha_blend });
            }
            color = store.color_of(material, classes::ColorModifier::Color)?;
            two_sided |= store.read_or(material, classes::ColorModifier::RenderTwoSided, false);
            alpha_blend |= store.read_or(material, classes::ColorModifier::AlphaBlend, false);
        }
        None
    }

    /// Reads the package, so a check made every frame uses `live_skin`.
    pub fn draw_skin(&self, skin: ObjectId) -> DrawSkin {
        match self.live_skin(skin) {
            DrawSkin::Constant { .. } | DrawSkin::Tinted { .. } if self.skin_chain(skin).all(|material| self.is_as_stored(material)) => DrawSkin::Material(skin),
            live => live,
        }
    }

    pub fn live_skin(&self, skin: ObjectId) -> DrawSkin {
        let store = &self.store;
        if let Some(painted) = self.painted_skin(skin) {
            return painted;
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

    fn canvas_model(&self, actor: ObjectId, lit: ObjectId, draw_type: EDrawType) -> Option<CanvasModel> {
        let store = &self.store;
        let (mesh, static_mesh) = match draw_type {
            EDrawType::Mesh => (store.read_or(actor, classes::Actor::Mesh, None)?, false),
            EDrawType::StaticMesh => (store.read_or(actor, classes::Actor::StaticMesh, None)?, true),
            _ => return None,
        };
        let unlit = store.read_or(lit, classes::Actor::bUnlit, false);
        let skins = store.objects_of(actor, classes::Actor::Skins).map(|id| id.map(|id| self.draw_skin(id))).collect();
        Some(CanvasModel { mesh, static_mesh, unlit, skins })
    }

    fn canvas_effect(&self, actor: ObjectId, draw_type: EDrawType, scene: CanvasScene) -> Option<CanvasEffect> {
        match draw_type {
            EDrawType::Sprite if scene.sprites_shown => Some(CanvasEffect::Sprite {
                texture: self.store.read_or(actor, classes::Actor::Texture, None)?,
                style: ERenderStyle::from_byte(self.store.read_or(actor, classes::Actor::Style, ERenderStyle::Normal as u8)),
            }),
            EDrawType::Particle => self.store.is_a(actor, Kind::Emitter).then(|| CanvasEffect::Particle {
                shown: scene.show_flags.map(|flags| show_bit_on(Some(flags), SHOW_PARTICLES)),
            }),
            _ => None,
        }
    }

    fn shown_by_flags(&self, actor: ObjectId, flags: Option<u32>) -> bool {
        let store = &self.store;
        let interpolation_point = || store.is_a(actor, INTERPOLATION_POINT);
        let kept_without_actors = || {
            store.is_a(actor, Kind::Brush) || store.is_a(actor, Kind::StaticMeshActor) || match self.draw_type_of(actor) {
                Some(EDrawType::AntiPortal) => true,
                Some(EDrawType::StaticMesh) => !interpolation_point(),
                _ => false,
            }
        };
        let has_static_mesh = || store.read_or(actor, classes::Actor::StaticMesh, None::<ObjectId>).is_some() && !interpolation_point();
        (show_bit_on(flags, SHOW_ACTORS) || kept_without_actors())
            && (show_bit_on(flags, SHOW_STATIC_MESHES) || !has_static_mesh())
            && (show_bit_on(flags, SHOW_FLUID) || !store.is_a(actor, Kind::FluidSurfaceInfo))
    }

    fn passes_filter(&mut self, actor: ObjectId, scene: CanvasScene) -> bool {
        if !self.shown_by_flags(actor, scene.show_flags) {
            return false;
        }
        if self.store.read_or(actor, classes::Actor::bCorona, false) {
            self.filter_corona(actor);
            return true;
        }
        if self.hidden_from(actor, scene.viewer, scene.behind) {
            return false;
        }
        let Some(controller) = scene.controller.filter(|_| show_bit_on(scene.show_flags, SHOW_CULLED)) else { return true };
        let target = self.view_target(controller);
        !self.culled_from(actor, target)
    }

    pub(super) fn sample_canvas_tree(&mut self, actor: ObjectId, scene: CanvasScene) -> Result<&CanvasActorSample, Error> {
        let start = self.media.canvas.actors.len();
        let sample = self.canvas_actor(actor, None, scene)?;
        self.media.canvas.actors.push(sample);
        let mut index = start;
        while let Some(sample) = self.media.canvas.actors.get(index) {
            let base = sample.actor;
            let children = if sample.model.is_some() { self.attachments_on_bones(base, |vm, child| vm.passes_filter(child, scene)) } else { Vec::new() };
            for child in children {
                let Some((parent, bone)) = self.bone_attachment(child) else { continue };
                if parent != base || self.media.canvas.actors[start..].iter().any(|sample| sample.actor == child) {
                    continue;
                }
                let parent = CanvasParent {
                    index,
                    bone,
                    relative_location: self.store.vector(child, classes::Actor::RelativeLocation),
                    relative_rotation: self.store.rotator_of(child, classes::Actor::RelativeRotation),
                };
                self.place_on_bone(child);
                let sample = self.canvas_actor(child, Some(parent), scene)?;
                self.media.canvas.actors.push(sample);
            }
            index += 1;
        }
        Ok(&self.media.canvas.actors[start])
    }

    fn canvas_actor(&mut self, actor: ObjectId, parent: Option<CanvasParent>, scene: CanvasScene) -> Result<CanvasActorSample, Error> {
        self.mark_rendered(actor)?;
        let lit = self.lighting_actor(actor);
        let draw_type = self.draw_type_of(actor);
        let model = draw_type.and_then(|draw_type| self.canvas_model(actor, lit, draw_type));
        let effect = draw_type.and_then(|draw_type| self.canvas_effect(actor, draw_type, scene));
        let crate::collision::Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        let glow = self.store.read_or(lit, classes::Actor::AmbientGlow, 0u8);
        let animated = model.as_ref().is_some_and(|model| !model.static_mesh);
        let pose = if animated { self.drawn_pose(actor).map(Box::new) } else { None };
        let ragdoll = if animated { self.ragdoll_pose(actor) } else { None };
        Ok(CanvasActorSample { parent, actor, location, rotation, scale, glow, model, effect, pre_pivot, pose, ragdoll })
    }

    pub fn take_canvas_actors(&mut self) -> Vec<CanvasActorSample> {
        std::mem::take(&mut self.media.canvas.actors)
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/canvas/actors.rs"]
mod tests;
