use std::any::TypeId;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::ecs::prelude::{Res, ResMut, Resource, World};
use bevy::ecs::system::SystemParam;
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::material::{AlphaMode, MaterialProperties};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipelineSpecializer, MeshPipelineKey, StandardMaterial, StandardMaterialKey, ViewKeyCache, alpha_mode_pipeline_key, base_specialize};
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_resource::{AsBindGroup, CachedRenderPipelineId, PipelineCache, SpecializedMeshPipelines, TextureFormat};
use bevy::render::renderer::{RenderAdapter, RenderDevice};
use bevy::render::view::{Msaa, RetainedViewEntity};
use p2_host::settings::Settings;
use rustc_hash::FxHashMap;

use super::{DepthOnlyPipelines, OPAQUE_PASS};
use crate::gpu::compiling::CompilingPipelines;
use crate::hud::loading::LoadingBackdrop;
use crate::hud::menu_background::{MenuBackground, Moment, OptionalHudWork, samples_supported};
use crate::lighting::actor_light::ActorLitMaterial;
use crate::modern::{mirror_on, needs_normals};

const LOOK_BITS: MeshPipelineKey = MeshPipelineKey::COLOR_TARGET_FORMAT_RESERVED_BITS.union(MeshPipelineKey::MSAA_RESERVED_BITS);

#[derive(Clone, Copy, Debug, PartialEq)]
enum HudMaterial {
    Standard,
    Actor,
}

impl HudMaterial {
    fn of(material: TypeId) -> Option<Self> {
        if material == TypeId::of::<StandardMaterial>() {
            Some(Self::Standard)
        } else if material == TypeId::of::<ActorLitMaterial>() {
            Some(Self::Actor)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HudLook {
    format: TextureFormat,
    samples: u32,
    mirror: bool,
    screen_bound: bool,
}

impl HudLook {
    fn view_bits(self) -> MeshPipelineKey {
        MeshPipelineKey::from_target_format(self.format) | MeshPipelineKey::from_msaa_samples(self.samples)
    }

    fn material_key(self, material: HudMaterial, current: &ErasedMaterialKey) -> ErasedMaterialKey {
        if material == HudMaterial::Standard {
            return current.clone();
        }
        let mut key = current.to_key::<<ActorLitMaterial as AsBindGroup>::Data>();
        let mut base = key.base;
        base.set(StandardMaterialKey::NORMAL_MAP, self.screen_bound);
        key.base = base;
        key.extension.mirror = self.mirror;
        ErasedMaterialKey::new(key)
    }
}

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(super) struct ModeLooks {
    classic: HudLook,
    modern: HudLook,
}

impl ExtractResource<RenderApp> for ModeLooks {
    type Source = Settings;

    fn extract_resource(settings: &Settings) -> Self {
        let level = |level| settings.configured_level(level);
        Self {
            classic: HudLook { format: TextureFormat::Rgba8UnormSrgb, samples: settings.classic_msaa_samples(), mirror: false, screen_bound: false },
            modern: HudLook { format: TextureFormat::Rgba16Float, samples: 1, mirror: mirror_on(level), screen_bound: needs_normals(level) },
        }
    }
}

impl ModeLooks {
    fn switch_from(self, view: MeshPipelineKey) -> Option<Switch> {
        let drawn = view.intersection(LOOK_BITS);
        let look = if drawn == self.classic.view_bits() {
            self.modern
        } else if drawn == self.modern.view_bits() {
            self.classic
        } else {
            return None;
        };
        Some(Switch { view, look })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Switch {
    view: MeshPipelineKey,
    look: HudLook,
}

pub(super) struct CarriedDraw<'a> {
    pub(super) color: CachedRenderPipelineId,
    pub(super) pass: u8,
    pub(super) material: TypeId,
    pub(super) mesh: &'a RenderMesh,
    pub(super) properties: &'a Arc<MaterialProperties>,
}

impl CarriedDraw<'_> {
    fn key(&self, view: MeshPipelineKey, material_key: ErasedMaterialKey) -> ErasedMaterialPipelineKey {
        let mesh_key = view
            | MeshPipelineKey::from_bits_retain(self.mesh.key_bits.bits())
            | self.properties.mesh_pipeline_key_bits.downcast::<MeshPipelineKey>()
            | alpha_bits(self.properties.alpha_mode, view.msaa_samples());
        ErasedMaterialPipelineKey { type_id: self.material, mesh_key: ErasedMeshPipelineKey::new(mesh_key), material_key }
    }

    fn key_after(&self, switch: Switch, material: HudMaterial) -> ErasedMaterialPipelineKey {
        let material_key = switch.look.material_key(material, &self.properties.material_key);
        self.key(switch.view.difference(LOOK_BITS) | switch.look.view_bits(), material_key)
    }
}

fn alpha_bits(alpha_mode: AlphaMode, samples: u32) -> MeshPipelineKey {
    alpha_mode_pipeline_key(alpha_mode, &Msaa::from_samples(samples))
}

pub(super) struct Request {
    pub(super) key: ErasedMaterialPipelineKey,
    pub(super) layout: MeshVertexBufferLayoutRef,
    pub(super) properties: Arc<MaterialProperties>,
    pub(super) hud_format: TextureFormat,
}

impl Request {
    pub(super) fn send(self, world: &mut World, moment: Moment) {
        let Self { key, layout, properties, hud_format } = self;
        if world.resource::<SpecializedMeshPipelines<MaterialPipelineSpecializer>>().get_pipeline(&key, &layout).is_some() {
            return;
        }
        let known = world.resource::<PipelineCache>().pipelines().count();
        if let Ok(id) = base_specialize(world, key, &layout, &properties)
            && id.id() >= known
            && let Some(mut optional) = world.get_resource_mut::<OptionalHudWork>()
        {
            optional.start(moment, id, hud_format);
        }
    }
}

struct AfterSwitch {
    key: ErasedMaterialPipelineKey,
    color: Option<CachedRenderPipelineId>,
    depth_settled: bool,
}

pub(super) struct Plan {
    switch: Switch,
    moment: Moment,
    depth: Option<(CachedRenderPipelineId, MeshPipelineKey)>,
    pending: bool,
}

impl Plan {
    fn see(&mut self, drawn: (CachedRenderPipelineId, MeshPipelineKey), pass: u8, after: &AfterSwitch, ready: impl Fn(CachedRenderPipelineId) -> bool) -> bool {
        let Some(color) = after.color else {
            self.pending = true;
            let asks = self.moment != Moment::Busy && ready(drawn.0);
            if asks {
                self.moment = Moment::Busy;
            }
            return asks;
        };
        self.pending |= !ready(color);
        if pass == OPAQUE_PASS && !after.depth_settled {
            self.depth.get_or_insert(drawn);
        }
        false
    }
}

#[derive(Resource, Default)]
pub(super) struct OtherMode {
    looks: Option<ModeLooks>,
    supported: Option<bool>,
    draws: FxHashMap<(CachedRenderPipelineId, MeshPipelineKey), AfterSwitch>,
    pub(super) next: Option<Request>,
}

impl OtherMode {
    fn follow(&mut self, looks: ModeLooks) {
        if self.looks != Some(looks) {
            *self = Self { looks: Some(looks), ..Self::default() };
        }
    }
}

#[derive(SystemParam)]
pub(super) struct ModeWarmup<'w> {
    looks: Option<Res<'w, ModeLooks>>,
    compiling: Option<Res<'w, CompilingPipelines>>,
    background: Res<'w, MenuBackground>,
    backdrop: Res<'w, LoadingBackdrop>,
    view_keys: Res<'w, ViewKeyCache>,
    specialized: Res<'w, SpecializedMeshPipelines<MaterialPipelineSpecializer>>,
    device: Res<'w, RenderDevice>,
    adapter: Res<'w, RenderAdapter>,
    optional: ResMut<'w, OptionalHudWork>,
    other: ResMut<'w, OtherMode>,
}

impl ModeWarmup<'_> {
    pub(super) fn plan(&mut self, hud: RetainedViewEntity) -> Option<Plan> {
        let looks = **self.looks.as_ref()?;
        self.other.follow(looks);
        let moment = if self.other.next.is_some() {
            Moment::Busy
        } else {
            Moment::now(self.compiling.as_ref()?, *self.background, *self.backdrop, Some(&self.optional))
        };
        let switch = looks.switch_from(*self.view_keys.get(&hud)?)?;
        let (device, adapter) = (&self.device, &self.adapter);
        let HudLook { format, samples, .. } = looks.classic;
        let supported = self
            .other
            .supported
            .get_or_insert_with(|| [format, CORE_3D_DEPTH_FORMAT].into_iter().all(|format| samples_supported(device, adapter, format, samples)));
        supported.then_some(Plan { switch, moment, depth: None, pending: false })
    }

    pub(super) fn follow(&mut self, plan: &mut Plan, draw: &CarriedDraw<'_>, cache: &PipelineCache) {
        let Some(material) = HudMaterial::of(draw.material) else { return };
        let drawn = (draw.color, alpha_bits(draw.properties.alpha_mode, plan.switch.look.samples));
        let layout = &draw.mesh.layout;
        let other = &mut *self.other;
        let after = match other.draws.entry(drawn) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let current = draw.key(plan.switch.view, draw.properties.material_key.clone());
                if self.specialized.get_pipeline(&current, layout) != Some(draw.color) {
                    return;
                }
                entry.insert(AfterSwitch { key: draw.key_after(plan.switch, material), color: None, depth_settled: false })
            }
        };
        if after.color.is_none() {
            after.color = self.specialized.get_pipeline(&after.key, layout);
        }
        if plan.see(drawn, draw.pass, after, |id| cache.get_render_pipeline(id).is_some()) {
            let hud_format = plan.switch.view.target_format();
            other.next = Some(Request { key: after.key.clone(), layout: layout.clone(), properties: draw.properties.clone(), hud_format });
        }
    }

    pub(super) fn finish(&mut self, plan: Plan, cache: &PipelineCache, depth: &mut DepthOnlyPipelines) -> bool {
        if plan.moment == Moment::Quiet
            && let Some(after) = plan.depth.and_then(|drawn| self.other.draws.get_mut(&drawn))
            && let Some(color) = after.color
        {
            let known = depth.unique.len();
            after.depth_settled = depth.request(cache, color);
            if let Some((_, id)) = depth.unique.get(known) {
                self.optional.start(plan.moment, *id, plan.switch.view.target_format());
            }
        }
        plan.pending
    }

    pub(super) fn report(&self, pending: bool) {
        if let Some(compiling) = &self.compiling {
            compiling.set_other_mode_pending(pending);
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/hud/slot_pass/other_mode.rs"]
mod tests;
