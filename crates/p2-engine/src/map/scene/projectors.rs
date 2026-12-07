use super::*;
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
    projector_box(projector.location, projector.rotation, side, depth)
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
