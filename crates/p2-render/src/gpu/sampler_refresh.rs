use bevy::app::{App, Plugin, PostUpdate, Update};
use bevy::asset::{Asset, AssetEvent, AssetEventSystems, AssetId, Assets};
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::prelude::{MessageReader, Res, ResMut, Resource, World};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Local, RunSystemOnce};
use bevy::image::{Image, ImageSamplerDescriptor};
use bevy::mesh::Mesh3d;
use bevy::pbr::{Lightmap, MeshExtractionSystems, StandardMaterial, init_render_lightmaps};
use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use p2_bevy_assets::TextureQuality;

use p2_host::settings::Settings;
use crate::lighting::actor_light::ActorLitMaterial;
use crate::world::blended::BlendedMaterial;
use crate::world::lightmapped::LightmappedMaterial;
use crate::world::mesh_light::MeshLitMaterial;
use crate::effects::particle_material::ParticleMaterial;
use crate::world::terrain_material::{TerrainLayerMaterial, TerrainMaterial};

pub(crate) struct SamplerRefreshPlugin;

impl Plugin for SamplerRefreshPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Settings>()
            .init_resource::<ChangedSamplers>()
            .add_systems(Update, refresh_samplers.run_if(needs_refresh).after(p2_host::settings::apply_texture_quality).in_set(crate::RenderFollowSystems))
            .add_systems(PostUpdate, incoming_samplers.after(AssetEventSystems));
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, (
                swap_samplers,
                reset_lightmap_bindings.run_if(lightmaps_changed),
            ).before(MeshExtractionSystems));
        }
    }
}

#[derive(Resource, Default)]
struct ChangedSamplers {
    descriptors: Vec<ImageSamplerDescriptor>,
    images: Vec<(AssetId<Image>, usize)>,
    reset_lightmaps: bool,
}

impl ChangedSamplers {
    fn add(&mut self, id: AssetId<Image>, descriptor: ImageSamplerDescriptor) {
        let index = self.descriptors.iter().position(|old| *old == descriptor).unwrap_or_else(|| {
            self.descriptors.push(descriptor);
            self.descriptors.len() - 1
        });
        self.images.push((id, index));
    }
}

fn needs_refresh(settings: Res<Settings>, changes: Res<ChangedSamplers>) -> bool {
    settings.is_changed() || !changes.images.is_empty()
}

// A worker can finish after the player changes filtering.
fn incoming_samplers(
    settings: Res<Settings>, mut quality: Local<TextureQuality>,
    mut events: MessageReader<AssetEvent<Image>>, mut images: ResMut<Assets<Image>>,
) {
    if settings.is_changed() {
        *quality = settings.texture_quality();
    }
    for event in events.read() {
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = event
            && let Some(descriptor) = images.get(*id).and_then(|image| quality.refreshed_sampler(image))
            && let Some(image) = images.get_mut_untracked(*id)
        {
            image.sampler = bevy::image::ImageSampler::Descriptor(descriptor);
        }
    }
}

fn refresh_samplers(world: &mut World, mut shown: Local<TextureQuality>) {
    let changes = &mut *world.resource_mut::<ChangedSamplers>();
    changes.descriptors.clear();
    changes.images.clear();
    changes.reset_lightmaps = false;
    let settings = world.resource_ref::<Settings>();
    if !settings.is_changed() {
        return;
    }
    let quality = settings.texture_quality();
    let previous = std::mem::replace(&mut *shown, quality);
    let rebind = !quality.same_sampling(&previous) && change_sampling(world, quality);
    if rebind {
        prepare_again::<StandardMaterial>(world, |_| true, |_| {});
        prepare_again::<TerrainMaterial>(world, |_| true, |_| {});
        prepare_again::<ParticleMaterial>(world, |_| true, |_| {});
    }
    if rebind || quality.detail_textures != previous.detail_textures || quality.detail_mip_bias != previous.detail_mip_bias {
        macro_rules! refresh_layers {
            ($material:ty) => {
                prepare_again::<$material>(world, |m| rebind || m.extension.detail.is_some(), |m| {
                    if m.extension.detail.is_some() {
                        m.extension.layers.set_detail_quality(quality);
                    }
                });
            };
        }
        refresh_layers!(MeshLitMaterial);
        refresh_layers!(LightmappedMaterial);
        refresh_layers!(ActorLitMaterial);
        refresh_layers!(BlendedMaterial);
        refresh_layers!(TerrainLayerMaterial);
    }
}

fn change_sampling(world: &mut World, quality: TextureQuality) -> bool {
    world.resource_scope(|world, mut changes: bevy::ecs::prelude::Mut<ChangedSamplers>| {
        let changes = &mut *changes;
        let mut images = world.resource_mut::<Assets<Image>>();
        for (id, image) in images.iter() {
            if let Some(descriptor) = quality.refreshed_sampler(image) {
                changes.add(id, descriptor);
            }
        }
        if changes.images.is_empty() {
            return false;
        }
        for &(id, index) in &changes.images {
            if let Some(image) = images.get_mut_untracked(id) {
                image.sampler = bevy::image::ImageSampler::Descriptor(changes.descriptors[index].clone());
            }
        }
        // A slab holds a clone of each GpuImage, so one change repopulates the visible slots together.
        let changed: rustc_hash::FxHashSet<_> = changes.images.iter().map(|&(id, _)| id).collect();
        changes.reset_lightmaps = world.query::<&Lightmap>().iter(world).any(|map| changed.contains(&map.image.id()));
        if changes.reset_lightmaps {
            for (mut map, mesh) in world.query::<(&mut Lightmap, Option<&mut Mesh3d>)>().iter_mut(world) {
                map.set_changed();
                if let Some(mut mesh) = mesh {
                    mesh.set_changed();
                }
            }
        }
        bevy::log::info!("texture quality: {} changed images, {} sampler descriptors, reset lightmaps {}", changes.images.len(), changes.descriptors.len(), changes.reset_lightmaps);
        true
    })
}

fn lightmaps_changed(changed: Extract<Res<ChangedSamplers>>) -> bool {
    changed.reset_lightmaps
}

fn reset_lightmap_bindings(world: &mut World) {
    // Bevy skips existing slab entries even for Changed<Lightmap>. Deferring to Render would
    // discard the fresh bindings for this frame.
    world.run_system_once(init_render_lightmaps).expect("render device and adapter are initialized");
}

fn prepare_again<M: Asset>(world: &mut World, affected: impl Fn(&M) -> bool, change: impl Fn(&mut M)) {
    let Some(mut store) = world.get_resource_mut::<Assets<M>>() else { return };
    let ids: Vec<_> = store.iter().filter_map(|(id, material)| affected(material).then_some(id)).collect();
    for id in ids {
        if let Some(material) = store.get_mut(id) {
            change(material.into_inner());
        }
    }
}

fn swap_samplers(changed: Extract<Res<ChangedSamplers>>, device: Res<RenderDevice>, mut images: ResMut<RenderAssets<GpuImage>>) {
    if changed.images.is_empty() {
        return;
    }
    let samplers: Vec<_> = changed.descriptors.iter().map(|desc| device.create_sampler(&desc.as_wgpu())).collect();
    for &(id, index) in &changed.images {
        if let Some(image) = images.get_mut(id) {
            image.sampler = samplers[index].clone();
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/sampler_refresh.rs"]
mod tests;
