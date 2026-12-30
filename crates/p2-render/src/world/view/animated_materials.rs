use super::*;
use super::materials::{MaterialEvents, MaterialStores};
use bevy::asset::{Asset, AssetId, RenderAssetUsages};
use bevy::render::Extract;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::settings::WgpuFeatures;
use bevy::render::texture::GpuImage;
use p2_assets::FadeLayer;
use p2_assets::combiner::MAX_STAGES;
use crate::lighting::actor_light::ActorLitMaterial;
use crate::effects::particle_material::ParticleMaterial;
use crate::world::shader_layers::{OwnLook, SkinColor, divides, projected_uv_rows, tinted};

#[derive(Resource, Default)]
pub struct AnimatedMaterials {
    pub(crate) switched: FxHashMap<AssetId<Image>, SwitchedLook>,
    pub(crate) switch_revision: u64,
    stage_bases: FxHashMap<MaterialId, Handle<Image>>,
    pub(super) watched: Vec<(MaterialId, Moving)>,
    rows: FxHashMap<MaterialId, u32>,
    free_rows: Vec<u32>,
    pub(super) skin_colors: FxHashMap<(ObjectId, Option<usize>), Vec<[u8; 4]>>,
    painted: FxHashMap<MaterialId, Painted>,
    fixed_skins: FxHashMap<MaterialId, SkinColor>,
    seconds: f64,
}

#[derive(Clone, Copy)]
struct Painted {
    skin: SkinColor,
    own: OwnLook,
    fade: Option<FadeLayer>,
}

#[derive(Clone)]
pub(super) enum Moving {
    Uv { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Secondary { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Stages(Staged),
    Color(FadeLayer),
}

impl AnimatedMaterials {
    pub(super) fn leave_map(&mut self) {
        self.switched.clear();
        self.switch_revision = self.switch_revision.wrapping_add(1);
        self.stage_bases.clear();
        self.skin_colors.clear();
        self.painted.clear();
        self.fixed_skins.clear();
    }

    pub(super) fn skin(&self, id: MaterialId) -> Option<SkinColor> {
        self.painted.get(&id).map(|painted| painted.skin).or_else(|| self.fixed_skins.get(&id).copied())
    }

    pub(crate) fn stage_base(&self, id: MaterialId) -> Option<&Handle<Image>> {
        self.stage_bases.get(&id)
    }

    pub(crate) fn watch(&mut self, material: impl Into<MaterialId>, section: &SectionView, base: Option<&Handle<Image>>) {
        let id = material.into();
        let staged = section.layers.stages.as_ref().filter(|_| id.runs_stages());
        let diffuse = section.layers.diffuse_stages().filter(|_| id.runs_stages());
        let switchable = section.layers.params.switchable() || base.is_some_and(|image| self.switched.contains_key(&image.id()));
        let cutout = matches!(section.alpha_mode, AlphaMode::Mask(..=1.0));
        if let Some(image) = base.filter(|_| (switchable || cutout) && diffuse.is_some()) {
            self.stage_bases.insert(id, image.clone());
        }
        let base = base.map(Handle::id);
        let base_uv = diffuse.map_or(&section.uv, |staged| &staged.outer_uv);
        if let Some(image) = base.filter(|_| id.moves_base() && !base_uv.is_empty()) {
            self.watched.push((id, Moving::Uv { modifiers: base_uv.clone(), image }));
        }
        let secondary = section.layers.flat_specular.as_ref().or(section.glow.as_ref());
        if let Some(image) = secondary.filter(|_| !section.layers.secondary_uv.is_empty()) {
            self.watched.push((id, Moving::Secondary { modifiers: section.layers.secondary_uv.clone(), image: image.id() }));
        }
        if let Some(staged) = staged.filter(|staged| staged.moving()) {
            self.watched.push((id, Moving::Stages(staged.clone())));
        }
        let Layers { skin_color, own, fade, .. } = section.layers;
        if let Some(skin) = skin_color.filter(|skin| skin.actor.is_some()) {
            self.painted.insert(id, Painted { skin, own, fade });
            return;
        }
        if let Some(skin) = skin_color.filter(|_| switchable) {
            self.fixed_skins.insert(id, skin);
        }
        if let Some(fade) = fade {
            self.watched.push((id, Moving::Color(fade)));
        }
    }

    pub(crate) fn alias(&mut self, from: MaterialId, to: MaterialId) {
        let copies: Vec<_> = self.watched.iter().filter(|(watched, _)| *watched == from).map(|(_, moving)| (to, moving.clone())).collect();
        self.watched.extend(copies);
        if let Some(image) = self.stage_bases.get(&from) {
            self.stage_bases.insert(to, image.clone());
        }
        if let Some(&painted) = self.painted.get(&from) {
            self.painted.insert(to, painted);
        }
        if let Some(&skin) = self.fixed_skins.get(&from) {
            self.fixed_skins.insert(to, skin);
        }
    }

    pub(super) fn forget(&mut self, id: MaterialId) {
        self.watched.retain(|(watched, _)| *watched != id);
        self.painted.remove(&id);
        self.fixed_skins.remove(&id);
        self.stage_bases.remove(&id);
        if let Some(row) = self.rows.remove(&id) {
            self.free_rows.push(row);
        }
    }
}

const BASE_TEXEL: usize = 0;
const SECONDARY_TEXEL: usize = 2;
const STAGE_TEXEL: usize = 4;
const MOVING_TEXELS: usize = STAGE_TEXEL + 2 * MAX_STAGES;
const FIRST_ROWS: u32 = 64;

#[derive(Resource, Default)]
pub(crate) struct MovingRows {
    image: Option<Handle<Image>>,
    capacity: u32,
    texels: Vec<[f32; 4]>,
}

fn rows_image(capacity: u32) -> Image {
    let size = Extent3d { width: MOVING_TEXELS as u32, height: capacity, depth_or_array_layers: 1 };
    Image::new_fill(size, TextureDimension::D2, &[0; 16], TextureFormat::Rgba32Float, RenderAssetUsages::RENDER_WORLD)
}

pub(super) struct RowSink<'a> {
    image: &'a Handle<Image>,
    row: u32,
    texels: &'a mut [[f32; 4]],
    changed: &'a mut bool,
}

impl RowSink<'_> {
    fn set(&mut self, at: usize, (u, v): (Vec4, Vec4)) {
        let pair = [u.to_array(), v.to_array()];
        if self.texels[at..at + 2] != pair {
            self.texels[at..at + 2].copy_from_slice(&pair);
            *self.changed = true;
        }
    }

    fn start(&mut self, layers: Option<&ShaderLayers>) {
        self.set(BASE_TEXEL, (Vec4::X, Vec4::Y));
        if let Some(layers) = layers {
            self.set(SECONDARY_TEXEL, (layers.secondary_u, layers.secondary_v));
            for (index, stage) in layers.stages.iter().enumerate() {
                self.set(STAGE_TEXEL + 2 * index, (stage.u, stage.v));
            }
        }
    }

    fn write(&mut self, moving: &Moving, seconds: f64, images: &Assets<Image>) {
        match moving {
            Moving::Uv { modifiers, image } => self.set(BASE_TEXEL, projected_uv_rows(modifiers, seconds, image_size(images, *image))),
            Moving::Secondary { modifiers, image } => self.set(SECONDARY_TEXEL, projected_uv_rows(modifiers, seconds, image_size(images, *image))),
            Moving::Stages(staged) => {
                for (index, stage) in staged.images.program.stages.iter().enumerate() {
                    if let Some(slot) = &stage.texture {
                        self.set(STAGE_TEXEL + 2 * index, staged.rows(slot, seconds));
                    }
                }
            }
            Moving::Color(_) => {}
        }
    }
}

pub(crate) struct Part<M, P> {
    get: fn(&M) -> &P,
    get_mut: fn(&mut M) -> &mut P,
}

pub(crate) struct RowsPart<M> {
    bound: fn(&M) -> (u32, Option<AssetId<Image>>),
    bind: fn(&mut M, u32, Option<Handle<Image>>),
    takes: fn(&M) -> bool,
}

fn unmasked(mode: AlphaMode) -> bool {
    !matches!(mode, AlphaMode::Mask(_))
}

fn uncut(mode: AlphaMode) -> bool {
    matches!(mode, AlphaMode::Opaque | AlphaMode::Multiply)
}

pub(crate) trait MovingParts: Asset + Sized {
    const BASE: Option<Part<Self, StandardMaterial>> = None;
    const BASE_ROWS: Option<Part<Self, [Vec4; 2]>> = None;
    const LAYERS: Option<Part<Self, ShaderLayers>> = None;
    const ROWS: Option<RowsPart<Self>> = None;

    fn staged_opacity(&self) -> Option<(AssetId<Image>, [Vec4; 2])> {
        None
    }

    fn base_with_layers(&self) -> Option<(&StandardMaterial, Option<&ShaderLayers>)> {
        let base = (Self::BASE?.get)(self);
        Some((base, Self::LAYERS.map(|part| (part.get)(self))))
    }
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
    ($($material:ty $({ rows: $takes:ident })?),*) => {$(
        impl MovingParts for $material {
            const BASE: Option<Part<Self, StandardMaterial>> = Some(Part { get: |material| &material.base, get_mut: |material| &mut material.base });
            const LAYERS: Option<Part<Self, ShaderLayers>> =
                Some(Part { get: |material| &material.extension.layers, get_mut: |material| &mut material.extension.layers });
            fn staged_opacity(&self) -> Option<(AssetId<Image>, [Vec4; 2])> {
                let layers = &self.extension.layers;
                let (stage, slot) = layers.opacity_stage()?;
                let rows = &layers.stages[stage];
                let image = self.extension.stage_images()[slot].as_ref()?;
                Some((image.id(), [rows.u, rows.v]))
            }

            $(const ROWS: Option<RowsPart<Self>> = Some(RowsPart {
                bound: |material| (material.extension.layers.moving_row, material.extension.moving.as_ref().map(Handle::id)),
                bind: |material, row, image| (material.extension.layers.moving_row, material.extension.moving) = (row, image),
                takes: |material| $takes(material.base.alpha_mode),
            });)?
        }
    )*};
}
layered_moving_parts!(
    TerrainLayerMaterial { rows: uncut },
    LightmappedMaterial { rows: uncut },
    MeshLitMaterial { rows: unmasked },
    BlendedMaterial { rows: uncut },
    ActorLitMaterial
);

fn write_part<M: MovingParts, P>(store: &mut Assets<M>, id: AssetId<M>, part: Option<Part<M, P>>, differs: impl Fn(&P) -> bool, set: impl FnOnce(&mut P)) -> bool {
    let Some(mut material) = store.get_mut(id) else { return false };
    if let Some(part) = part
        && differs((part.get)(&material))
    {
        set((part.get_mut)(&mut material));
    }
    true
}

fn write_secondary_uv<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, uv: (Vec4, Vec4)) -> bool {
    write_part(store, id, M::LAYERS, |layers| (layers.secondary_u, layers.secondary_v) != uv, |layers| (layers.secondary_u, layers.secondary_v) = uv)
}

fn write_row_moves<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, part: &RowsPart<M>, row: Option<RowSink<'_>>, moving: &Moving, seconds: f64, images: &Assets<Image>) -> Option<bool> {
    let Some(material) = store.get(id) else { return Some(false) };
    let mut row = row.filter(|_| (part.takes)(material));
    let wanted = row.as_ref().map_or((0, None), |row| (row.row, Some(row.image.id())));
    if (part.bound)(material) != wanted {
        let layers = M::LAYERS.map(|layers| *(layers.get)(material));
        let mut material = store.get_mut(id)?;
        (part.bind)(&mut material, wanted.0, row.as_ref().map(|row| row.image.clone()));
        if let Some(base) = M::BASE {
            (base.get_mut)(&mut material).uv_transform = Affine2::IDENTITY;
        }
        if let Some(row) = row.as_mut() {
            row.start(layers.as_ref());
        }
    }
    let mut row = row?;
    row.write(moving, seconds, images);
    Some(true)
}

fn base_transform(u: Vec4, v: Vec4) -> (Affine2, (Vec4, Vec4)) {
    if divides(u, v) {
        return (Affine2::IDENTITY, (u, v));
    }
    (Affine2::from_cols(Vec2::new(u.x, v.x), Vec2::new(u.y, v.y), Vec2::new(u.z, v.z)), (Vec4::ZERO, Vec4::ZERO))
}

pub(super) fn write_color<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, color: Color) -> bool {
    write_part(store, id, M::BASE, |base| base.base_color != color, |base| base.base_color = color)
}

pub(super) fn write_moving<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, moving: &Moving, seconds: f64, images: &Assets<Image>, row: Option<RowSink<'_>>) -> bool {
    if let Moving::Color(fade) = moving {
        let [r, g, b, a] = crate::world::scene::linear_tint(Some(fade.color(seconds)));
        let color = Color::linear_rgba(r, g, b, a);
        return write_color(store, id, color);
    }
    if let Some(part) = &M::ROWS
        && let Some(kept) = write_row_moves(store, id, part, row, moving, seconds, images)
    {
        return kept;
    }
    match moving {
        Moving::Uv { modifiers, image } => {
            let (u, v) = projected_uv_rows(modifiers, seconds, image_size(images, *image));
            let (transform, divided) = base_transform(u, v);
            write_part(store, id, M::BASE, |base| base.uv_transform != transform, |base| base.uv_transform = transform)
                && write_part(store, id, M::BASE_ROWS, |rows| *rows != [u, v], |rows| *rows = [u, v])
                && write_part(store, id, M::LAYERS, |layers| (layers.base_u, layers.base_v) != divided, |layers| (layers.base_u, layers.base_v) = divided)
        }
        Moving::Secondary { modifiers, image } => write_secondary_uv(store, id, projected_uv_rows(modifiers, seconds, image_size(images, *image))),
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
        Moving::Color(_) => true,
    }
}

fn skin_color(inner: [u8; 4], outer: [u8; 4], fade: Option<FadeLayer>, seconds: f64) -> Color {
    let color = match fade {
        Some(fade) => FadeLayer { outer: Some(tinted(outer, fade.outer)), ..fade }.color(seconds),
        None => tinted(outer, Some(inner)),
    };
    let [r, g, b, a] = crate::world::scene::linear_tint(Some(color));
    Color::linear_rgba(r, g, b, a)
}

pub(super) fn apply_skin_colors(mut animated: ResMut<AnimatedMaterials>, mut stores: MaterialStores) {
    if animated.painted.is_empty() {
        return;
    }
    let AnimatedMaterials { painted, skin_colors, seconds, .. } = &mut *animated;
    painted.retain(|&id, &mut Painted { skin, own, fade }| {
        let actor = skin.actor.filter(|_| !own.color_modifier);
        let outer = actor.and_then(|actor| skin_colors.get(&actor)?.get(skin.slot)).copied().unwrap_or([255; 4]);
        stores.color(id, skin_color(own.color.unwrap_or([255; 4]), outer, fade, *seconds))
    });
}

/// Watched and painted entries leave when their next write finds no material. Nothing writes these two tables each frame.
pub(super) fn release_retired(mut animated: ResMut<AnimatedMaterials>, mut events: MaterialEvents) {
    if animated.stage_bases.is_empty() && animated.fixed_skins.is_empty() {
        return;
    }
    let AnimatedMaterials { stage_bases, fixed_skins, .. } = &mut *animated;
    events.each_removed(|id| {
        stage_bases.remove(&id);
        fixed_skins.remove(&id);
    });
}

pub(super) fn animate_materials(
    (time, facts, mut clock): (Res<Time>, Res<FrameFacts>, bevy::ecs::system::Local<f64>),
    (mut animated, mut shared, device): (ResMut<AnimatedMaterials>, ResMut<MovingRows>, Option<Res<RenderDevice>>),
    mut images: ResMut<Assets<Image>>,
    mut stores: MaterialStores,
) {
    if !facts.paused {
        *clock += time.delta_secs_f64();
    }
    animated.seconds = *clock;
    let AnimatedMaterials { watched, rows, free_rows, .. } = &mut *animated;
    // The rows texture holds 32-bit floats, which a texture binding that filters takes only with this feature.
    let drawn = device.is_some_and(|device| device.features().contains(WgpuFeatures::FLOAT32_FILTERABLE));
    let wanted = if drawn { watched.iter().filter(|(material, _)| material.takes_rows()).count() as u32 } else { 0 };
    if wanted > shared.capacity {
        shared.capacity = wanted.next_power_of_two().max(FIRST_ROWS);
        shared.image = Some(images.add(rows_image(shared.capacity)));
    }
    let mut changed = false;
    let MovingRows { image, texels, .. } = shared.bypass_change_detection();
    watched.retain(|(material, moving)| {
        let row = image.as_ref().filter(|_| drawn && material.takes_rows()).map(|image| {
            let next = rows.len() as u32;
            let index = *rows.entry(*material).or_insert_with(|| free_rows.pop().unwrap_or(next));
            let start = index as usize * MOVING_TEXELS;
            if texels.len() < start + MOVING_TEXELS {
                texels.resize(start + MOVING_TEXELS, [0.0; 4]);
            }
            RowSink { image, row: index + 1, texels: &mut texels[start..start + MOVING_TEXELS], changed: &mut changed }
        });
        let kept = stores.write(*material, moving, *clock, &images, row);
        if !kept && let Some(index) = rows.remove(material) {
            free_rows.push(index);
        }
        kept
    });
    if changed {
        shared.set_changed();
    }
}

#[derive(Resource, Default)]
pub(super) struct RenderMovingRows {
    image: Option<AssetId<Image>>,
    texels: Vec<[f32; 4]>,
    dirty: Option<std::ops::Range<usize>>,
    uploaded: Option<bevy::render::render_resource::TextureId>,
}

impl RenderMovingRows {
    fn update(&mut self, image: Option<AssetId<Image>>, rows: &[[f32; 4]]) {
        let count = rows.len() / MOVING_TEXELS;
        if image != self.image || self.texels.len() != rows.len() {
            self.image = image;
            self.texels.clear();
            self.texels.extend_from_slice(rows);
            self.dirty = Some(0..count);
            self.uploaded = None;
            return;
        }
        fn bytes(row: &[[f32; 4]]) -> &[u8] { bytemuck::cast_slice(row) }
        let mut pairs = self.texels.as_chunks::<MOVING_TEXELS>().0.iter().zip(rows.as_chunks::<MOVING_TEXELS>().0);
        let Some(first) = pairs.position(|(a, b)| bytes(a) != bytes(b)) else { return };
        let end = pairs.rposition(|(a, b)| bytes(a) != bytes(b)).map_or(first + 1, |i| first + 2 + i);
        let span = first * MOVING_TEXELS..end * MOVING_TEXELS;
        self.texels[span.clone()].copy_from_slice(&rows[span]);
        let dirty = self.dirty.get_or_insert(first..end);
        dirty.start = dirty.start.min(first);
        dirty.end = dirty.end.max(end);
    }
}

pub(super) fn extract_moving_rows(rows: Extract<Res<MovingRows>>, mut out: ResMut<RenderMovingRows>) {
    if rows.is_changed() {
        out.update(rows.image.as_ref().map(Handle::id), &rows.texels);
    }
}

pub(super) fn write_moving_rows(mut out: ResMut<RenderMovingRows>, images: Res<RenderAssets<GpuImage>>, queue: Res<RenderQueue>) {
    let Some(gpu) = out.image.and_then(|image| images.get(image)) else { return };
    let count = out.texels.len() / MOVING_TEXELS;
    if count > gpu.texture_descriptor.size.height as usize {
        return;
    }
    if out.uploaded != Some(gpu.texture.id()) {
        out.dirty = Some(0..count);
        out.uploaded = Some(gpu.texture.id());
    }
    let Some(rows) = out.dirty.take().filter(|span| !span.is_empty()) else { return };
    let bytes = bytemuck::cast_slice(&out.texels[rows.start * MOVING_TEXELS..rows.end * MOVING_TEXELS]);
    p2_host::frame_stats::add(p2_host::frame_stats::Stat::AnimatedBytes, bytes.len() as u64);
    queue.write_texture(
        TexelCopyTextureInfo { texture: &gpu.texture, mip_level: 0, origin: Origin3d { x: 0, y: rows.start as u32, z: 0 }, aspect: TextureAspect::All },
        bytes,
        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((MOVING_TEXELS * size_of::<[f32; 4]>()) as u32), rows_per_image: None },
        Extent3d { width: MOVING_TEXELS as u32, height: rows.len() as u32, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/animated_materials.rs"]
mod tests;
