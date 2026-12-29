use bevy::app::{App, PostUpdate, Startup};
use bevy::asset::{AssetEventSystems, Assets, Handle, RenderAssetUsages, uuid_handle};
use bevy::ecs::prelude::{Local, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::BufferId;
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::{Render, RenderApp, RenderSystems};
use p2_host::settings::{ModernLevel, Settings};

use crate::MaterialBindingSystems;
use crate::gpu::shaders::ModernKey;
use crate::lighting::actor_light::HardwareLighting;
use crate::lighting::lamps::AddedMaterials;
use crate::post::debug_view::DebugView;
use crate::world::blended::OpaqueDecals;
use crate::world::lightmapped::BakedLight;
use crate::world::material_class::level_bits;
use crate::world::mesh_light::DynamicLit;
use crate::world::terrain_material::{TerrainLayer, TerrainLayers};

/// The one buffer every lit material binds at 135: the settings its shader reads at run time.
pub(crate) const MODERN_FLAGS: Handle<ShaderBuffer> = uuid_handle!("c63346de-9d02-49eb-a7e3-80c22a701d47");
const FLAGS_BYTES: usize = 16;

#[derive(Resource, ExtractResource, Clone, Copy, Debug, Default, PartialEq)]
#[extract_app(RenderApp)]
pub struct ModernFlags {
    pub bits: u32,
    pub key: ModernKey,
}

impl ModernFlags {
    pub(crate) fn of(settings: &Settings, debug_view: DebugView) -> Self {
        let levels = level_bits(settings.material_level(), settings.modern_level(ModernLevel::LampSize));
        let bits = u32::from(u16::from(super::modern_flag(settings)) | levels | debug_view.flag_bits());
        Self { bits, key: ModernKey { mirror: super::mirror_on(|level| settings.modern_level(level)), debug_views: debug_view != DebugView::Off } }
    }
}

pub(crate) trait ModernBound {
    fn modern_binding(&self) -> (&Handle<ShaderBuffer>, ModernKey);

    fn bind_modern(&mut self, key: ModernKey);
}

macro_rules! modern_bound {
    ($name:ident) => {
        impl crate::modern::ModernBound for $name {
            fn modern_binding(&self) -> (&bevy::asset::Handle<bevy::render::storage::ShaderBuffer>, crate::gpu::shaders::ModernKey) {
                (&self.modern_flags, self.modern)
            }

            fn bind_modern(&mut self, key: crate::gpu::shaders::ModernKey) {
                self.modern_flags = crate::modern::MODERN_FLAGS;
                self.modern = key;
            }
        }
    };
}
pub(crate) use modern_bound;

struct ModernFlagsPlugin;

impl bevy::app::Plugin for ModernFlagsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModernFlags>().add_plugins(ExtractResourcePlugin::<ModernFlags>::default()).add_systems(Startup, add_flags_buffer).add_systems(
            PostUpdate,
            (bind_modern::<BakedLight>, bind_modern::<DynamicLit>, bind_modern::<HardwareLighting>, bind_modern::<TerrainLayers>, bind_modern::<TerrainLayer>, bind_modern::<OpaqueDecals>)
                .in_set(MaterialBindingSystems)
                .before(AssetEventSystems),
        );
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(Render, write_modern_flags.in_set(RenderSystems::PrepareResources));
        }
    }
}

pub(crate) fn add_modern_flags(app: &mut App) {
    if !app.is_plugin_added::<ModernFlagsPlugin>() {
        app.add_plugins(ModernFlagsPlugin);
    }
}

pub(super) fn flags_from_settings(app: &mut App) {
    add_modern_flags(app);
    app.add_systems(PostUpdate, follow_modern_flags.before(MaterialBindingSystems));
}

fn add_flags_buffer(buffers: Option<ResMut<Assets<ShaderBuffer>>>) {
    if let Some(mut buffers) = buffers {
        let _ = buffers.insert(&MODERN_FLAGS, ShaderBuffer::new(vec![0; FLAGS_BYTES], RenderAssetUsages::RENDER_WORLD));
    }
}

fn follow_modern_flags(settings: Res<Settings>, debug_view: Res<DebugView>, mut flags: ResMut<ModernFlags>) {
    let now = ModernFlags::of(&settings, *debug_view);
    if *flags != now {
        *flags = now;
    }
}

fn bind_modern<E: MaterialExtension + ModernBound>(
    flags: Res<ModernFlags>,
    materials: Option<ResMut<Assets<ExtendedMaterial<StandardMaterial, E>>>>,
    mut added: AddedMaterials<ExtendedMaterial<StandardMaterial, E>>,
    mut bound: Local<Option<ModernKey>>,
) {
    let Some(mut materials) = materials else { return };
    let key = flags.key;
    let changed = bound.replace(key) != Some(key);
    let stale = |material: &ExtendedMaterial<StandardMaterial, E>| material.extension.modern_binding() != (&MODERN_FLAGS, key);
    added.refresh(changed, &mut materials, stale, |material| material.extension.bind_modern(key));
}

fn write_modern_flags(flags: Res<ModernFlags>, storage: Res<RenderAssets<GpuShaderBuffer>>, queue: Res<RenderQueue>, mut written: Local<Option<(BufferId, u32)>>) {
    let Some(gpu) = storage.get(&MODERN_FLAGS) else { return };
    let now = (gpu.buffer.id(), flags.bits);
    if *written != Some(now) {
        queue.write_buffer(&gpu.buffer, 0, &flags.bits.to_le_bytes());
        *written = Some(now);
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/modern/flags.rs"]
mod tests;
