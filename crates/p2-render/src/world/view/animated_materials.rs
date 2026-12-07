use super::*;
use super::materials::MaterialStores;
use bevy::asset::{Asset, AssetId};
use crate::lighting::actor_light::ActorLitMaterial;
use crate::effects::particle_material::ParticleMaterial;

#[derive(Resource, Default)]
pub struct AnimatedMaterials(pub(super) Vec<(MaterialId, Moving)>);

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
        if let Some(image) = base.filter(|_| material.moves_base() && !base_uv.is_empty()) {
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

pub(crate) struct Part<M, P> {
    get: fn(&M) -> &P,
    get_mut: fn(&mut M) -> &mut P,
}

/// The parts of a material the animation writes; a part a material does not hold is never registered on it.
pub(crate) trait MovingParts: Asset + Sized {
    const BASE: Option<Part<Self, StandardMaterial>> = None;
    /// The base UV rows of a material whose own shader applies them in place of a `StandardMaterial` base.
    const BASE_ROWS: Option<Part<Self, [Vec4; 2]>> = None;
    const LAYERS: Option<Part<Self, ShaderLayers>> = None;
}

impl MovingParts for StandardMaterial {
    const BASE: Option<Part<Self, Self>> = Some(Part { get: |material| material, get_mut: |material| material });
}

impl MovingParts for SkyStandardMaterial {
    const BASE: Option<Part<Self, StandardMaterial>> = Some(Part { get: |material| &material.base, get_mut: |material| &mut material.base });
}

impl MovingParts for TerrainMaterial {}

impl MovingParts for ParticleMaterial {
    const BASE_ROWS: Option<Part<Self, [Vec4; 2]>> = Some(Part { get: |material| &material.params.uv, get_mut: |material| &mut material.params.uv });
}

macro_rules! layered_moving_parts {
    ($($material:ty),*) => {$(
        impl MovingParts for $material {
            const BASE: Option<Part<Self, StandardMaterial>> = Some(Part { get: |material| &material.base, get_mut: |material| &mut material.base });
            const LAYERS: Option<Part<Self, ShaderLayers>> =
                Some(Part { get: |material| &material.extension.layers, get_mut: |material| &mut material.extension.layers });
        }
    )*};
}
layered_moving_parts!(TerrainLayerMaterial, LightmappedMaterial, MeshLitMaterial, BlendedMaterial, ActorLitMaterial);

/// An `AssetMut` marks its asset changed only when written through, so an unchanged material is not uploaded.
fn write_part<M: MovingParts, P>(store: &mut Assets<M>, id: AssetId<M>, part: Option<Part<M, P>>, differs: impl Fn(&P) -> bool, set: impl FnOnce(&mut P)) -> bool {
    let Some(mut material) = store.get_mut(id) else { return false };
    if let Some(part) = part
        && differs((part.get)(&material))
    {
        set((part.get_mut)(&mut material));
    }
    true
}

fn write_specular_uv<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, uv: (Vec4, Vec4)) -> bool {
    write_part(store, id, M::LAYERS, |layers| (layers.specular_u, layers.specular_v) != uv, |layers| (layers.specular_u, layers.specular_v) = uv)
}

pub(super) fn write_moving<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, moving: &Moving, seconds: f64, images: &Assets<Image>) -> bool {
    match moving {
        Moving::Uv { modifiers, image } => {
            let (u, v) = uv_rows(modifiers, seconds, image_size(images, *image));
            let transform = Affine2::from_cols(Vec2::new(u.x, v.x), Vec2::new(u.y, v.y), Vec2::new(u.z, v.z));
            write_part(store, id, M::BASE, |base| base.uv_transform != transform, |base| base.uv_transform = transform)
                && write_part(store, id, M::BASE_ROWS, |rows| *rows != [u, v], |rows| *rows = [u, v])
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
            write_part(store, id, M::LAYERS, differs, set)
        }
    }
}

pub(super) fn animate_materials(
    (time, facts, mut clock): (Res<Time>, Res<FrameFacts>, bevy::ecs::system::Local<f64>),
    mut animated: ResMut<AnimatedMaterials>,
    images: Res<Assets<Image>>,
    mut stores: MaterialStores,
) {
    if !facts.paused {
        *clock += time.delta_secs_f64();
    }
    animated.0.retain(|(material, moving)| stores.write(*material, moving, *clock, &images));
}
