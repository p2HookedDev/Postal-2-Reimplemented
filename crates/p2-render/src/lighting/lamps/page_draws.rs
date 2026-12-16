use bevy::ecs::prelude::{Res, ResMut};
use bevy::render::diagnostic::DiagnosticsRecorder;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{LoadOp, PipelineCache};
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;

use super::LampAtlas;
use super::atlas::{AtlasGpu, FACE_AXES, FACE_STRIDE, FaceView, TileJob, draw_tiles, push_face, record_timed};
use super::mover_pass::view_rows;
use super::pages::{PAGE_TEXELS, PageDraws, PageKey, page_crop};
use crate::gpu::stage_encoder::{Prepared, StageEncoder};

const LABEL: &str = "lamp pages";

/// A whole 90 degree face with no guard texels, cropped to the page and its apron.
fn page_uniform(bytes: &mut Vec<u8>, position: [f32; 3], radius: f32, levels: u8, key: PageKey) {
    let mut rows = view_rows(FACE_AXES[usize::from(key.face)], position, radius, PAGE_TEXELS, 1.0, 0.0);
    rows[4][0] = 1.0;
    let [scale, x, y] = page_crop(levels, key);
    push_face(bytes, rows, [scale, x, y, 0.0]);
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn draw_lamp_pages(
    mut draws: ResMut<PageDraws>,
    atlas: Res<LampAtlas>,
    gpu: Res<AtlasGpu>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    mut stage: ResMut<StageEncoder<Prepared>>,
    recorder: Option<Res<DiagnosticsRecorder>>,
) {
    if draws.draws.is_empty() {
        return;
    }
    let target = atlas.image.as_ref().and_then(|image| images.get(image));
    let found = atlas.bake.as_ref().zip(target).and_then(|(bake, target)| {
        let top = target.texture_descriptor.size.height.checked_sub(atlas.pool_rows).filter(|_| draws.pool_side == atlas.pool_side)?;
        Some((bake, gpu.ready(&cache, target, bake)?, top))
    });
    let Some((bake, ready, top)) = found else {
        draws.dropped = true;
        return;
    };
    let pages: Vec<_> = draws.draws.iter().filter_map(|page| Some((page, bake.casters(page.key.lamp)?))).collect();
    if pages.is_empty() {
        return;
    }
    let mut uniforms = Vec::with_capacity(pages.len() * FACE_STRIDE as usize);
    for (page, casters) in &pages {
        page_uniform(&mut uniforms, casters.position, casters.radius, page.levels, page.key);
    }
    let Some(faces) = gpu.faces_group(&device, &cache, LABEL, uniforms) else {
        draws.dropped = true;
        return;
    };
    let jobs: Vec<TileJob> = pages
        .into_iter()
        .zip(0u64..)
        .map(|((page, casters), at)| {
            let (x, y) = draws.corner(page.slot);
            TileJob {
                lamp: casters.draw,
                faces: &faces,
                views: vec![FaceView { uniform: (at * FACE_STRIDE) as u32, x, y: top + y, size: PAGE_TEXELS }],
                range: casters.solid,
            }
        })
        .collect();
    record_timed(&device, &mut stage, recorder.as_deref(), |encoder| draw_tiles(encoder, &ready, bake, LoadOp::Load, &jobs));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::lamps::pages::PAGE_APRON;

    #[test]
    fn the_whole_face_page_fills_its_slot_but_one_apron_texel() {
        let [scale, x, y] = page_crop(1, PageKey { lamp: 0, face: 0, mip: 0, x: 0, y: 0 });
        assert_eq!((x, y), (0.0, 0.0));
        let face_edge_texels = (1.0 - scale) * 0.5 * PAGE_TEXELS as f32;
        assert!((face_edge_texels - PAGE_APRON as f32).abs() < 1e-4, "{face_edge_texels}");
    }

    #[test]
    fn a_page_draw_has_no_guard_and_carries_its_crop() {
        let key = PageKey { lamp: 0, face: 2, mip: 1, x: 1, y: 0 };
        let mut bytes = Vec::new();
        page_uniform(&mut bytes, [1.0, 2.0, 3.0], 500.0, 3, key);
        assert_eq!(bytes.len(), FACE_STRIDE as usize);
        let values: Vec<f32> = bytes.chunks(4).map(|value| f32::from_le_bytes(value.try_into().unwrap())).collect();
        assert_eq!(values[16], 1.0);
        let [scale, x, y] = page_crop(3, key);
        assert_eq!(values[20..24], [scale, x, y, 0.0]);
    }
}
