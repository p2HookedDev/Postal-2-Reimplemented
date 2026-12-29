use super::*;
use super::materials::MaterialStores;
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
use crate::world::shader_layers::{divides, projected_uv_rows};

#[derive(Resource, Default)]
pub struct AnimatedMaterials {
    pub(super) watched: Vec<(MaterialId, Moving)>,
    rows: FxHashMap<MaterialId, u32>,
    free_rows: Vec<u32>,
}

#[derive(Clone)]
pub(super) enum Moving {
    Uv { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Specular { modifiers: Vec<UvModifier>, image: AssetId<Image> },
    Stages(Staged),
    Color(FadeLayer),
}

impl AnimatedMaterials {
    pub(crate) fn watch(&mut self, material: &SectionMaterial, section: &SectionView, base: Option<AssetId<Image>>) {
        let id = MaterialId::from(material);
        let staged = section.layers.stages.as_ref().filter(|_| material.runs_stages());
        let base_uv = staged.map_or(&section.uv, |staged| &staged.outer_uv);
        if let Some(image) = base.filter(|_| material.moves_base() && !base_uv.is_empty()) {
            self.watched.push((id, Moving::Uv { modifiers: base_uv.clone(), image }));
        }
        if let Some(specular) = section.layers.flat_specular.as_ref().filter(|_| !section.layers.specular_uv.is_empty()) {
            self.watched.push((id, Moving::Specular { modifiers: section.layers.specular_uv.clone(), image: specular.id() }));
        }
        if let Some(staged) = staged.filter(|staged| staged.moving()) {
            self.watched.push((id, Moving::Stages(staged.clone())));
        }
        if let Some(fade) = section.layers.fade {
            self.watched.push((id, Moving::Color(fade)));
        }
    }

    pub(crate) fn alias(&mut self, from: MaterialId, to: MaterialId) {
        let copies: Vec<_> = self.watched.iter().filter(|(watched, _)| *watched == from).map(|(_, moving)| (to, moving.clone())).collect();
        self.watched.extend(copies);
    }

    pub(super) fn forget(&mut self, material: &SectionMaterial) {
        let id = MaterialId::from(material);
        self.watched.retain(|(watched, _)| *watched != id);
        if let Some(row) = self.rows.remove(&id) {
            self.free_rows.push(row);
        }
    }
}

const BASE_TEXEL: usize = 0;
const SPECULAR_TEXEL: usize = 2;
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
            self.set(SPECULAR_TEXEL, (layers.specular_u, layers.specular_v));
            for (index, stage) in layers.stages.iter().enumerate() {
                self.set(STAGE_TEXEL + 2 * index, (stage.u, stage.v));
            }
        }
    }

    fn write(&mut self, moving: &Moving, seconds: f64, images: &Assets<Image>) {
        match moving {
            Moving::Uv { modifiers, image } => self.set(BASE_TEXEL, projected_uv_rows(modifiers, seconds, image_size(images, *image))),
            Moving::Specular { modifiers, image } => self.set(SPECULAR_TEXEL, uv_rows(modifiers, seconds, image_size(images, *image))),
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

fn write_specular_uv<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, uv: (Vec4, Vec4)) -> bool {
    write_part(store, id, M::LAYERS, |layers| (layers.specular_u, layers.specular_v) != uv, |layers| (layers.specular_u, layers.specular_v) = uv)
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

pub(super) fn write_moving<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, moving: &Moving, seconds: f64, images: &Assets<Image>, row: Option<RowSink<'_>>) -> bool {
    if let Moving::Color(fade) = moving {
        let [r, g, b, a] = crate::world::scene::linear_tint(Some(fade.color(seconds)));
        let color = Color::linear_rgba(r, g, b, a);
        return write_part(store, id, M::BASE, |base| base.base_color != color, |base| base.base_color = color);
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
        Moving::Color(_) => true,
    }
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
    let AnimatedMaterials { watched, rows, free_rows } = &mut *animated;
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
mod tests {
    use super::*;

    #[test]
    fn material_updates_merge_until_uploaded_and_reset_on_resize() {
        let mut out = RenderMovingRows::default();
        let mut rows = vec![[0.0; 4]; MOVING_TEXELS * 8];
        out.update(None, &rows);
        assert_eq!(out.dirty.take(), Some(0..8));
        out.update(None, &rows);
        assert!(out.dirty.is_none());
        rows[5 * MOVING_TEXELS][2] = 4.0;
        out.update(None, &rows);
        assert_eq!(out.dirty, Some(5..6));
        rows[MOVING_TEXELS][1] = -0.0;
        rows[3 * MOVING_TEXELS][0] = 1.0;
        out.update(None, &rows);
        assert_eq!(out.dirty.take(), Some(1..6));
        assert_eq!(out.texels[MOVING_TEXELS][1].to_bits(), (-0.0f32).to_bits());
        out.update(Some(Handle::<Image>::default().id()), &rows);
        assert_eq!(out.dirty.take(), Some(0..8));
        rows.truncate(MOVING_TEXELS);
        out.update(out.image, &rows);
        assert_eq!(out.dirty, Some(0..1));
    }

    fn panned() -> Moving {
        Moving::Uv { modifiers: vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }], image: Handle::<Image>::default().id() }
    }

    fn write<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, image: &Handle<Image>, texels: &mut [[f32; 4]], seconds: f64) -> bool {
        let mut changed = false;
        let row = RowSink { image, row: 1, texels, changed: &mut changed };
        assert!(write_moving(store, id, &panned(), seconds, &Assets::default(), Some(row)));
        changed
    }

    fn panned_u(seconds: f64) -> [f32; 4] {
        let Moving::Uv { modifiers, .. } = panned() else { unreachable!() };
        uv_rows(&modifiers, seconds, [1.0, 1.0]).0.to_array()
    }

    #[test]
    fn a_static_mesh_material_is_bound_to_its_row_once_and_then_only_its_row_moves() {
        let mut store = Assets::<MeshLitMaterial>::default();
        let id = store.add(MeshLitMaterial { base: StandardMaterial::default(), extension: DynamicLit::default() }).id();
        let image = Handle::<Image>::default();
        let mut texels = [[0.0; 4]; MOVING_TEXELS];

        assert!(write(&mut store, id, &image, &mut texels, 0.25));
        let bound = store.get(id).cloned().expect("the material stays");
        assert_eq!((bound.extension.layers.moving_row, bound.extension.moving.as_ref().map(Handle::id)), (1, Some(image.id())));
        assert_eq!(bound.base.uv_transform, Affine2::IDENTITY);
        assert_eq!(texels[BASE_TEXEL], panned_u(0.25));

        assert!(write(&mut store, id, &image, &mut texels, 0.5));
        let after = store.get(id).expect("the material stays");
        assert_eq!((after.extension.layers, after.base.uv_transform), (bound.extension.layers, bound.base.uv_transform));
        assert_eq!(texels[BASE_TEXEL], panned_u(0.5));
        assert!(!write(&mut store, id, &image, &mut texels, 0.5));
    }

    #[test]
    fn a_masked_material_keeps_its_written_moves() {
        let mut store = Assets::<MeshLitMaterial>::default();
        let masked = StandardMaterial { alpha_mode: AlphaMode::Mask(0.5), ..StandardMaterial::default() };
        let id = store.add(MeshLitMaterial { base: masked, extension: DynamicLit::default() }).id();
        let mut texels = [[0.0; 4]; MOVING_TEXELS];

        assert!(!write(&mut store, id, &Handle::default(), &mut texels, 0.25));
        let drawn = store.get(id).expect("the material stays");
        assert_eq!(drawn.extension.layers.moving_row, 0);
        assert_eq!(drawn.base.uv_transform.translation.x, panned_u(0.25)[2]);
    }

    #[test]
    fn a_lightmapped_material_reads_its_rows_only_while_no_pass_cuts_its_base() {
        for (alpha_mode, rows) in [(AlphaMode::Opaque, true), (AlphaMode::Multiply, true), (AlphaMode::Blend, false), (AlphaMode::Mask(0.5), false), (AlphaMode::Add, false)] {
            let mut store = Assets::<LightmappedMaterial>::default();
            let base = StandardMaterial { alpha_mode, ..StandardMaterial::default() };
            let id = store.add(LightmappedMaterial { base, extension: BakedLight::default() }).id();
            let mut texels = [[0.0; 4]; MOVING_TEXELS];
            assert_eq!(write(&mut store, id, &Handle::default(), &mut texels, 0.25), rows, "{alpha_mode:?}");
            let drawn = store.get(id).expect("the material stays");
            assert_eq!(drawn.extension.layers.moving_row, u32::from(rows), "{alpha_mode:?}");
            let bound_x = if rows { 0.0 } else { panned_u(0.25)[2] };
            assert_eq!(drawn.base.uv_transform.translation.x, bound_x, "{alpha_mode:?}");
        }
        assert!(unmasked(AlphaMode::Blend) && !unmasked(AlphaMode::Mask(0.5)));
    }

    #[test]
    fn a_dividing_base_keeps_an_identity_transform_and_hands_its_rows_to_the_layers() {
        let (u, v) = (Vec4::new(4.0, 0.0, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, 2.0));
        assert_eq!(base_transform(u, v), (Affine2::IDENTITY, (u, v)));
    }

    #[test]
    fn an_affine_base_becomes_the_bound_transform_with_no_layer_rows() {
        let (u, v) = (Vec4::new(2.0, 0.0, 0.25, 0.0), Vec4::new(0.0, 3.0, 0.5, 0.0));
        let (transform, rows) = base_transform(u, v);
        assert_eq!(transform.transform_point2(Vec2::new(1.0, 1.0)), Vec2::new(2.25, 3.5));
        assert_eq!(rows, (Vec4::ZERO, Vec4::ZERO));
    }

    #[test]
    fn a_moved_affine_base_without_shared_rows_leaves_the_layer_rows_zero() {
        let mut store = Assets::<MeshLitMaterial>::default();
        let id = store.add(MeshLitMaterial { base: StandardMaterial::default(), extension: DynamicLit::default() }).id();
        assert!(write_moving(&mut store, id, &panned(), 0.25, &Assets::default(), None));
        let drawn = store.get(id).expect("the material stays");
        assert_eq!(drawn.base.uv_transform.translation.x, panned_u(0.25)[2]);
        assert_eq!((drawn.extension.layers.base_u, drawn.extension.layers.base_v), (Vec4::ZERO, Vec4::ZERO));
    }
}
