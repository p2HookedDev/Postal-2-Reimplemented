use super::*;
use crate::actors::{PROJECT_ACTOR, PROJECT_BSP, PROJECT_STATIC_MESH, PROJECT_TERRAIN};
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use p2_assets::{Model, poly_flags};
use p2_render::effects::decal_tag::{ALPHA_REF_SHIFT, ALPHA_TEST, MATERIAL_BLENDING_SHIFT, PROJECTOR, TAGGED, TARGETS_SHIFT};
use p2_vm::projector::{BspClip, Frustum, ProjectorShape, frustum, whole_polygon_reach};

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

pub(crate) fn bsp_only(tag: u32) -> u32 {
    tag & !(u32::from(PROJECT_TERRAIN | PROJECT_STATIC_MESH | PROJECT_ACTOR) << TARGETS_SHIFT)
}

fn blend_bits(blending: u8, alpha_ref: Option<u8>) -> u32 {
    alpha_ref.map_or(0, |alpha_ref| ALPHA_TEST | u32::from(alpha_ref) << ALPHA_REF_SHIFT) | u32::from(blending)
}

pub(crate) fn plain_projector_blend(final_blend: Option<FinalBlend>) -> u32 {
    final_blend.map_or(u32::from(FrameBufferBlending::Modulate.byte()), |inner| blend_bits(inner.blending.byte(), inner.alpha_ref))
}

/// A projector's decal boxes as spans along its axis, all `side` wide: `frustum` takes every target; `bsp_only` are
/// the stretches an unclipped projection's whole BSP polygons reach past either end of it.
#[derive(Debug)]
pub(crate) struct ProjectorSpans {
    pub side: f32,
    pub frustum: (f32, f32),
    pub bsp_only: Vec<(f32, f32)>,
}

pub(crate) fn projector_shape(projector: &ProjectorActor, texels: Vec2) -> ProjectorShape {
    ProjectorShape {
        location: projector.location,
        rotation: projector.rotation,
        texels: texels.to_array(),
        draw_scale: projector.draw_scale,
        fov: projector.fov,
        max_trace_distance: projector.max_trace,
        rotating: false,
    }
}

pub(crate) fn projector_spans(projector: &ProjectorActor, texels: Vec2, model: Option<&Model>) -> ProjectorSpans {
    let frustum = frustum(&projector_shape(projector, texels));
    let [x, y, z] = projector.rotation.axes();
    let offsets = frustum.vertices.map(|v| v - projector.location);
    let side = offsets.iter().map(|o| o.dot(y).abs().max(o.dot(z).abs())).fold(0.0, f32::max) * 2.0;
    let depth = offsets.iter().map(|o| o.dot(x)).fold(0.0, f32::max);
    let whole = projector.bsp_clip == BspClip::WholePolygon && projector.targets.0 & PROJECT_BSP != 0;
    let bsp_only = model
        .filter(|_| whole)
        .and_then(|model| bsp_reach(&frustum, projector.location, x, model))
        .map(|(near, far)| [(near, -DECAL_BACK_REACH), (depth, far)].into_iter().filter(|&(start, end)| end > start).collect())
        .unwrap_or_default();
    ProjectorSpans { side, frustum: (-DECAL_BACK_REACH, depth), bsp_only }
}

fn bsp_reach(frustum: &Frustum, location: Vector, axis: Vector, model: &Model) -> Option<(f32, f32)> {
    let hidden = poly_flags::INVISIBLE | poly_flags::PORTAL | poly_flags::FAKE_BACKDROP;
    let bound = |pick: fn(f32, f32) -> f32, from: f32| [0, 1, 2].map(|k| frustum.vertices.iter().fold(from, |m, v| pick(m, v[k])));
    let (low, high) = (bound(f32::min, f32::MAX), bound(f32::max, f32::MIN));
    let polygons: Vec<Vec<Vector>> = model
        .nodes
        .iter()
        .filter(|node| node.num_vertices >= 3 && model.surfaces.get(node.surface).is_some_and(|surface| surface.poly_flags & hidden == 0))
        .filter_map(|node| model.verts.get(node.vert_pool..node.vert_pool + usize::from(node.num_vertices)))
        .filter(|verts| {
            let points = || verts.iter().filter_map(|v| model.points.get(v.point));
            (0..3).all(|k| points().any(|p| p[k] >= low[k]) && points().any(|p| p[k] <= high[k]))
        })
        .filter_map(|verts| verts.iter().map(|v| model.points.get(v.point).map(|&p| Vector::from(p))).collect::<Option<Vec<_>>>())
        .collect();
    whole_polygon_reach(frustum, location, axis, polygons.iter().map(Vec::as_slice))
}

const GRADIENT_SAMPLES: usize = 256;

/// The gradient's colour and alpha down a box spanning `start..end` ahead of the projector, near end first. Retail's V
/// at distance d is (d + a) / b, a = M / N in whole numbers, b = N M / (N - 2), M the trace distance and N the gradient
/// texture's height; its U is always 0, so only the first column is read.
pub(crate) fn gradient_fade(column: &[[u8; 4]], max_trace: i32, (start, end): (f32, f32)) -> Vec<[u8; 4]> {
    let n = i32::try_from(column.len()).unwrap_or(i32::MAX).max(3);
    let a = (max_trace / n) as f32;
    let b = (n * max_trace) as f32 / (n - 2) as f32;
    let last = column.len().saturating_sub(1);
    (0..GRADIENT_SAMPLES)
        .map(|i| {
            let d = start + (i as f32 + 0.5) / GRADIENT_SAMPLES as f32 * (end - start);
            let row = ((d + a) / b * n as f32 - 0.5).clamp(0.0, last as f32);
            let (low, t) = (row.floor() as usize, row.fract());
            let (from, to) = (column.get(low).copied().unwrap_or_default(), column.get((low + 1).min(last)).copied().unwrap_or_default());
            std::array::from_fn(|c| (f32::from(from[c]) + (f32::from(to[c]) - f32::from(from[c])) * t).round() as u8)
        })
        .collect()
}

pub(crate) fn texture_rgba(game: &mut Game, path: &str) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let (package, export) = game.export_by_path(path)?;
    let parsed = game.texture(package, export_reference(export))?;
    p2_assets::mip_rgba(&parsed.texture, 0, parsed.palette.as_deref())
}

pub(crate) fn gradient_column(game: &mut Game, path: &str) -> Option<Vec<[u8; 4]>> {
    let (width, height, rgba) = texture_rgba(game, path)?;
    Some(rgba.iter().step_by(width.max(1) as usize).take(height as usize).copied().collect())
}

pub(crate) fn gradient_image(column: &[[u8; 4]], max_trace: i32, span: (f32, f32)) -> Image {
    let size = Extent3d { width: 1, height: GRADIENT_SAMPLES as u32, depth_or_array_layers: 1 };
    Image::new(size, TextureDimension::D2, gradient_fade(column, max_trace, span).concat(), TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD)
}

const DECAL_BACK_REACH: f32 = 2.0;

pub fn projector_box(location: Vector, rotation: Rotator, side: f32, (start, end): (f32, f32)) -> Transform {
    let axes = rotator_matrix(rotation);
    let (x, y, z) = (axes.x_axis.truncate(), axes.y_axis.truncate(), axes.z_axis.truncate());
    let center = Vec3::from_array(location.into()) + x * (start + end) / 2.0;
    let matrix = Mat4::from_cols((y * side).extend(0.0), (z * side).extend(0.0), (-x * (end - start)).extend(0.0), center.extend(1.0));
    Transform::from_matrix(p2_bevy_assets::AXIS_SWAP * matrix)
}
