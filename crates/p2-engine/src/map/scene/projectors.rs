use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use p2_render::effects::decal_tag::{ALPHA_REF_SHIFT, ALPHA_TEST, MATERIAL_BLENDING_SHIFT, PROJECTOR, TAGGED, TARGETS_SHIFT};

pub(crate) fn projector_tag(projector: &ProjectorActor, final_blend: Option<FinalBlend>) -> u32 {
    let (blending, alpha_ref) = match final_blend {
        Some(inner) if projector.material_blending == ProjectorBlending::None => (inner.blending, inner.alpha_ref),
        _ => {
            let blending = match projector.blending {
                ProjectorBlending::AlphaBlend => FrameBufferBlending::AlphaBlend,
                ProjectorBlending::Add => FrameBufferBlending::Translucent,
                _ => FrameBufferBlending::Modulate,
            };
            (blending, None)
        }
    };
    let blending = blending.byte();
    let tagged = if projector.tagged { TAGGED } else { 0 };
    PROJECTOR | tagged | blend_bits(blending, alpha_ref) | u32::from(projector.targets.0) << TARGETS_SHIFT | u32::from(projector.material_blending as u8) << MATERIAL_BLENDING_SHIFT
}

fn blend_bits(blending: u8, alpha_ref: Option<u8>) -> u32 {
    alpha_ref.map_or(0, |alpha_ref| ALPHA_TEST | u32::from(alpha_ref) << ALPHA_REF_SHIFT) | u32::from(blending)
}

pub(crate) fn plain_projector_blend(final_blend: Option<FinalBlend>) -> u32 {
    final_blend.map_or(u32::from(FrameBufferBlending::Modulate.byte()), |inner| blend_bits(inner.blending.byte(), inner.alpha_ref))
}

pub(crate) fn projector_transform(projector: &ProjectorActor, texels: Vec2) -> Transform {
    let (side, depth) = projector_reach(projector, texels);
    projector_box(projector.location, projector.rotation, side, depth)
}

const GRADIENT_SAMPLES: usize = 256;

/// The gradient's colour and alpha down the projector's box, near end first. Retail's gradient V at a distance d ahead
/// of the projector is (d + a) / b, with a = M / N in whole numbers and b = N M / (N - 2), M the trace distance and N
/// the gradient texture's height; its U is always 0, so only the first column is read.
pub(crate) fn gradient_fade(column: &[[u8; 4]], max_trace: i32, depth: f32) -> Vec<[u8; 4]> {
    let n = i32::try_from(column.len()).unwrap_or(i32::MAX).max(3);
    let a = (max_trace / n) as f32;
    let b = (n * max_trace) as f32 / (n - 2) as f32;
    let last = column.len().saturating_sub(1);
    (0..GRADIENT_SAMPLES)
        .map(|i| {
            let d = -DECAL_BACK_REACH + (i as f32 + 0.5) / GRADIENT_SAMPLES as f32 * (depth + DECAL_BACK_REACH);
            let row = ((d + a) / b * n as f32 - 0.5).clamp(0.0, last as f32);
            let (low, t) = (row.floor() as usize, row.fract());
            let (from, to) = (column.get(low).copied().unwrap_or_default(), column.get((low + 1).min(last)).copied().unwrap_or_default());
            std::array::from_fn(|c| (f32::from(from[c]) + (f32::from(to[c]) - f32::from(from[c])) * t).round() as u8)
        })
        .collect()
}

pub(crate) fn gradient_image(game: &mut Game, path: &str, projector: &ProjectorActor, texels: Vec2) -> Option<Image> {
    let (package, export) = game.export_by_path(path)?;
    let parsed = game.texture(package, export_reference(export))?;
    let (width, height, rgba) = p2_assets::mip_rgba(&parsed.texture, 0, parsed.palette.as_deref())?;
    let column: Vec<[u8; 4]> = rgba.iter().step_by(width.max(1) as usize).take(height as usize).copied().collect();
    let fade = gradient_fade(&column, projector.max_trace, projector_reach(projector, texels).1);
    let size = Extent3d { width: 1, height: GRADIENT_SAMPLES as u32, depth_or_array_layers: 1 };
    Some(Image::new(size, TextureDimension::D2, fade.concat(), TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD))
}

fn projector_reach(projector: &ProjectorActor, texels: Vec2) -> (f32, f32) {
    let frustum = p2_vm::projector::frustum(&p2_vm::projector::ProjectorShape {
        location: projector.location,
        rotation: projector.rotation,
        texels: texels.to_array(),
        draw_scale: projector.draw_scale,
        fov: projector.fov,
        max_trace_distance: projector.max_trace,
        rotating: false,
    });
    let [x, y, z] = projector.rotation.axes();
    let offsets = frustum.vertices.map(|v| v - projector.location);
    let side = offsets.iter().map(|o| o.dot(y).abs().max(o.dot(z).abs())).fold(0.0, f32::max) * 2.0;
    let depth = offsets.iter().map(|o| o.dot(x)).fold(0.0, f32::max);
    (side, depth)
}

const DECAL_BACK_REACH: f32 = 2.0;

pub fn projector_box(location: Vector, rotation: Rotator, side: f32, trace: f32) -> Transform {
    let axes = rotator_matrix(rotation);
    let (x, y, z) = (axes.x_axis.truncate(), axes.y_axis.truncate(), axes.z_axis.truncate());
    let depth = trace + DECAL_BACK_REACH;
    let center = Vec3::from_array(location.into()) + x * (trace - DECAL_BACK_REACH) / 2.0;
    let matrix = Mat4::from_cols((y * side).extend(0.0), (z * side).extend(0.0), (-x * depth).extend(0.0), center.extend(1.0));
    Transform::from_matrix(p2_bevy_assets::AXIS_SWAP * matrix)
}
