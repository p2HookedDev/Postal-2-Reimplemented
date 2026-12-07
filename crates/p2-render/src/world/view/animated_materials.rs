use super::*;
use bevy::asset::{Asset, AssetId};
use crate::lighting::actor_light::ActorLitMaterial;

#[derive(Resource, Default)]
pub struct AnimatedMaterials(pub(super) Vec<(MaterialId, Moving)>);

/// A drawn material's id in its own store, so the animation writes it without guessing its type.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaterialId {
    Standard(AssetId<StandardMaterial>),
    SkyStandard(AssetId<SkyStandardMaterial>),
    Blended(AssetId<BlendedMaterial>),
    Terrain(AssetId<TerrainLayerMaterial>),
    TerrainPass(AssetId<TerrainMaterial>),
    Lightmapped(AssetId<LightmappedMaterial>),
    MeshLit(AssetId<MeshLitMaterial>),
    ActorLit(AssetId<ActorLitMaterial>),
}

impl From<&SectionMaterial> for MaterialId {
    fn from(material: &SectionMaterial) -> Self {
        match material {
            SectionMaterial::Standard(handle) => Self::Standard(handle.id()),
            SectionMaterial::SkyStandard(handle) => Self::SkyStandard(handle.id()),
            SectionMaterial::Blended(handle) => Self::Blended(handle.id()),
            SectionMaterial::Terrain(handle) => Self::Terrain(handle.id()),
            SectionMaterial::TerrainPass(handle) => Self::TerrainPass(handle.id()),
            SectionMaterial::Lightmapped(handle) => Self::Lightmapped(handle.id()),
            SectionMaterial::MeshLit(handle) => Self::MeshLit(handle.id()),
        }
    }
}

#[derive(Clone)]
pub(super) enum Moving {
    Uv { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Specular { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Stages(Staged),
}

impl AnimatedMaterials {
    pub(crate) fn watch(&mut self, material: &SectionMaterial, section: &SectionView, base: Option<AssetId<Image>>) {
        let id = MaterialId::from(material);
        let staged = section.layers.stages.as_ref().filter(|_| material.runs_stages());
        let base_uv = staged.map_or(&section.uv, |staged| &staged.outer_uv);
        if let Some(image) = base.filter(|_| !base_uv.is_empty()) {
            self.0.push((id, Moving::Uv { modifiers: base_uv.clone(), image }));
        }
        if let Some(specular) = section.layers.flat_specular.as_ref().filter(|_| !section.layers.specular_uv.is_empty()) {
            self.0.push((id, Moving::Specular { modifiers: section.layers.specular_uv.clone(), image: specular.id() }));
        }
        if let Some(staged) = staged.filter(|staged| staged.moving()) {
            self.0.push((id, Moving::Stages(staged.clone())));
        }
    }

    pub(crate) fn alias(&mut self, from: MaterialId, to: MaterialId) {
        let copies: Vec<_> = self.0.iter().filter(|(watched, _)| *watched == from).map(|(_, moving)| (to, moving.clone())).collect();
        self.0.extend(copies);
    }

    pub(super) fn forget(&mut self, material: &SectionMaterial) {
        let id = MaterialId::from(material);
        self.0.retain(|(watched, _)| *watched != id);
    }
}

/// The parts of a material the animation writes.
pub(crate) trait MovingParts: Asset {
    fn base(&self) -> Option<&StandardMaterial> {
        None
    }
    fn base_mut(&mut self) -> Option<&mut StandardMaterial> {
        None
    }
    fn layers(&self) -> Option<&ShaderLayers> {
        None
    }
    fn layers_mut(&mut self) -> Option<&mut ShaderLayers> {
        None
    }
}

impl MovingParts for StandardMaterial {
    fn base(&self) -> Option<&StandardMaterial> {
        Some(self)
    }
    fn base_mut(&mut self) -> Option<&mut StandardMaterial> {
        Some(self)
    }
}

impl MovingParts for SkyStandardMaterial {
    fn base(&self) -> Option<&StandardMaterial> {
        Some(&self.base)
    }
    fn base_mut(&mut self) -> Option<&mut StandardMaterial> {
        Some(&mut self.base)
    }
}

impl MovingParts for TerrainMaterial {}

impl MovingParts for TerrainLayerMaterial {
    fn layers(&self) -> Option<&ShaderLayers> {
        Some(&self.extension.layers)
    }
    fn layers_mut(&mut self) -> Option<&mut ShaderLayers> {
        Some(&mut self.extension.layers)
    }
}

macro_rules! layered_moving_parts {
    ($($material:ty),*) => {$(
        impl MovingParts for $material {
            fn base(&self) -> Option<&StandardMaterial> {
                Some(&self.base)
            }
            fn base_mut(&mut self) -> Option<&mut StandardMaterial> {
                Some(&mut self.base)
            }
            fn layers(&self) -> Option<&ShaderLayers> {
                Some(&self.extension.layers)
            }
            fn layers_mut(&mut self) -> Option<&mut ShaderLayers> {
                Some(&mut self.extension.layers)
            }
        }
    )*};
}
layered_moving_parts!(LightmappedMaterial, MeshLitMaterial, BlendedMaterial, ActorLitMaterial);

/// Writes only what changed (an `AssetMut` marks its asset changed only when written through), so an unchanged
/// material is not uploaded again; false once the material is gone.
fn write_part<M: MovingParts, P: ?Sized>(store: &mut Assets<M>, id: AssetId<M>, part: fn(&M) -> Option<&P>, part_mut: fn(&mut M) -> Option<&mut P>, differs: impl Fn(&P) -> bool, set: impl FnOnce(&mut P)) -> bool {
    let Some(mut material) = store.get_mut(id) else { return false };
    if part(&material).is_some_and(differs)
        && let Some(part) = part_mut(&mut material)
    {
        set(part);
    }
    true
}

fn write_specular_uv<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, uv: (Vec4, Vec4)) -> bool {
    write_part(store, id, M::layers, M::layers_mut, |layers| (layers.specular_u, layers.specular_v) != uv, |layers| (layers.specular_u, layers.specular_v) = uv)
}

fn write_moving<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, moving: &Moving, seconds: f32, images: &Assets<Image>) -> bool {
    match moving {
        Moving::Uv { modifiers, image } => {
            let (u, v) = uv_rows(modifiers, seconds, image_size(images, *image));
            let transform = Affine2::from_cols(Vec2::new(u.x, v.x), Vec2::new(u.y, v.y), Vec2::new(u.z, v.z));
            write_part(store, id, M::base, M::base_mut, |base| base.uv_transform != transform, |base| base.uv_transform = transform)
        }
        Moving::Specular { modifiers, image } => write_specular_uv(store, id, uv_rows(modifiers, seconds, image_size(images, *image))),
        Moving::Stages(staged) => {
            let rows: Vec<_> = staged.images.program.stages.iter().map(|stage| stage.texture.as_ref().map(|slot| staged.rows(slot, seconds))).collect();
            let differs = |layers: &ShaderLayers| layers.stages.iter().zip(&rows).any(|(data, row)| row.is_some_and(|row| (data.u, data.v) != row));
            let set = |layers: &mut ShaderLayers| {
                for (data, row) in layers.stages.iter_mut().zip(&rows) {
                    if let Some(row) = row {
                        (data.u, data.v) = *row;
                    }
                }
            };
            write_part(store, id, M::layers, M::layers_mut, differs, set)
        }
    }
}

#[derive(SystemParam)]
pub(super) struct MaterialStores<'w> {
    standard: ResMut<'w, Assets<StandardMaterial>>,
    sky_standard: ResMut<'w, Assets<SkyStandardMaterial>>,
    lightmapped: ResMut<'w, Assets<LightmappedMaterial>>,
    mesh_lit: ResMut<'w, Assets<MeshLitMaterial>>,
    blended: ResMut<'w, Assets<BlendedMaterial>>,
    terrain_layers: ResMut<'w, Assets<TerrainLayerMaterial>>,
    terrain_passes: ResMut<'w, Assets<TerrainMaterial>>,
    actor_lit: ResMut<'w, Assets<ActorLitMaterial>>,
}

impl MaterialStores<'_> {
    /// False once the material is gone.
    fn write(&mut self, material: MaterialId, moving: &Moving, seconds: f32, images: &Assets<Image>) -> bool {
        match material {
            MaterialId::Standard(id) => write_moving(&mut self.standard, id, moving, seconds, images),
            MaterialId::SkyStandard(id) => write_moving(&mut self.sky_standard, id, moving, seconds, images),
            MaterialId::Lightmapped(id) => write_moving(&mut self.lightmapped, id, moving, seconds, images),
            MaterialId::MeshLit(id) => write_moving(&mut self.mesh_lit, id, moving, seconds, images),
            MaterialId::Blended(id) => write_moving(&mut self.blended, id, moving, seconds, images),
            MaterialId::Terrain(id) => write_moving(&mut self.terrain_layers, id, moving, seconds, images),
            MaterialId::TerrainPass(id) => write_moving(&mut self.terrain_passes, id, moving, seconds, images),
            MaterialId::ActorLit(id) => write_moving(&mut self.actor_lit, id, moving, seconds, images),
        }
    }
}

pub(super) fn animate_materials(
    (time, facts, mut clock): (Res<Time>, Res<FrameFacts>, bevy::ecs::system::Local<f32>),
    mut animated: ResMut<AnimatedMaterials>,
    images: Res<Assets<Image>>,
    mut stores: MaterialStores,
) {
    if !facts.paused {
        *clock += time.delta_secs();
    }
    let seconds = *clock;
    animated.0.retain(|(material, moving)| stores.write(*material, moving, seconds, &images));
}
