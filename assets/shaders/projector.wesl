import package::p2_render::color::BLOOD_BODY;
import package::p2_render::modern_base::LUMINANCE;
import bevy_pbr::render::pbr_types::PbrInput;
import package::p2_render::color::to_display;
import package::p2_render::color::to_linear;
import package::p2_render::decal_walk::{DRY_MASK, DRY_SHIFT, DRY_TINT, DecalList, DecalWalk, FADE_MASK, FADE_SHIFT, FB_ALPHA_BLEND, FB_ALPHA_MODULATE, FB_BRIGHTEN, FB_DARKEN, FB_LIQUID, FB_MODULATE, FB_OVERWRITE, FB_TRANSLUCENT, PB_ADD, PB_ALPHA_BLEND, PB_MODULATE, PROJECTOR, WOUND, decal_texel, decal_walk, next_decal, projector_texel, projector_uv};
import bevy_pbr::render::mesh_view_bindings::view;

const SINK_OF_WIDTH: f32 = 0.15;
const SINK_LEAST_FACING: f32 = 0.25;

fn sink(tag: u32, texel: vec4<f32>) -> f32 {
    let light = dot(texel.rgb, LUMINANCE);
    switch tag & 0x7u {
        case FB_MODULATE: { return saturate(1.0 - 2.0 * light); }
        case FB_ALPHA_BLEND, FB_ALPHA_MODULATE: { return texel.a * (1.0 - light); }
        case FB_DARKEN: { return light; }
        default: { return 0.0; }
    }
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn sunk_uv(walk: DecalWalk) -> vec2<f32> {
    if (walk.tag & WOUND) != 0u || walk.normal_map_texture_index >= 0 || walk.base_color_texture_index < 0 {
        return walk.uv;
    }
    let ray = normalize(walk.world_position - view.world_position.xyz);
    let facing = max(-dot(ray, normalize(walk.axis)), SINK_LEAST_FACING);
    let slide = vec2(dot(ray, walk.u_axis), -dot(ray, walk.v_axis)) * SINK_OF_WIDTH / (length(walk.u_axis) * facing);
    let first = sink(walk.tag, decal_texel(walk.base_color_texture_index, projector_uv(walk, walk.uv)));
    let second = sink(walk.tag, decal_texel(walk.base_color_texture_index, projector_uv(walk, walk.uv + slide * first)));
    return clamp(walk.uv + slide * 0.5 * (first + second), vec2(0.0), vec2(1.0));
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn next_pasted_decal(walk: ptr<function, DecalWalk>, list: DecalList, pooled: bool) -> bool {
    while next_decal(walk, list, list.hits) {
        if ((*walk).tag & (PROJECTOR | 0x7u)) != (PROJECTOR | FB_LIQUID) && !(pooled && (*walk).normal_map_texture_index >= 0) {
            return true;
        }
    }
    return false;
}

fn project(pbr_input: PbrInput, list: DecalList, texture: vec3<f32>, color: vec4<f32>, surface: u32, pooled: bool, relief: bool) -> vec4<f32> {
    var out = color;
@if(CLUSTERED_DECALS_ARE_USABLE) {
    var walk = decal_walk(list, pbr_input.world_position.xyz);
    var base = vec3(0.0);
    var frame = vec3(0.0);
    var shine = 1.0;
    var drawn = false;
    while next_pasted_decal(&walk, list, pooled) {
        var uv = walk.uv;
        if relief {
            uv = sunk_uv(walk);
        }
        var texel = projector_texel(pbr_input, walk.tag, walk.base_color_texture_index, walk.axis, projector_uv(walk, uv), surface);
        if texel.a < 0.0 {
            continue;
        }
        if !drawn {
            base = to_display(texture);
            frame = to_display(color.rgb);
            shine = clamp(dot(frame, LUMINANCE) / max(dot(base, LUMINANCE), 0.04), 0.0, 2.0);
            drawn = true;
        }
        var projected = to_display(texel.rgb);
        if walk.gradient_texture_index >= 0 {
            let fade = decal_texel(walk.gradient_texture_index, vec2(0.5, 0.5 - walk.height));
            let mode = walk.tag & 0x7u;
            if mode == FB_MODULATE {
                projected = mix(fade.rgb, projected, fade.a);
            } else if mode == FB_ALPHA_BLEND {
                texel.a *= fade.a;
            } else if mode == FB_TRANSLUCENT {
                projected *= fade.a;
            }
        }
        let material = (walk.tag >> 8u) & 0x3u;
        var src = projected;
        if material == PB_MODULATE {
            src = projected * base;
        } else if material == PB_ALPHA_BLEND {
            src = mix(projected, base, texel.a);
        } else if material == PB_ADD {
            src = min(projected + base, vec3(1.0));
        }
        let under = frame;
        if walk.normal_map_texture_index >= 0 {
            frame = mix(frame, to_display(BLOOD_BODY) * shine, texel.a);
        } else {
            switch walk.tag & 0x7u {
                case FB_OVERWRITE: { frame = src; }
                case FB_MODULATE: { frame = 2.0 * src * frame; }
                case FB_ALPHA_BLEND: { frame = mix(frame, src, texel.a); }
                case FB_ALPHA_MODULATE: { frame = src + frame * (1.0 - texel.a); }
                case FB_TRANSLUCENT: { frame = src + frame; }
                case FB_DARKEN: { frame = frame * (1.0 - src); }
                case FB_BRIGHTEN: { frame = src + frame * (1.0 - src); }
                default: {}
            }
        }
        let dry = (walk.tag >> DRY_SHIFT) & DRY_MASK;
        if dry != 0u {
            frame = mix(frame, frame * DRY_TINT, f32(dry) / 15.0 * saturate(distance(frame, under) * 2.0));
        }
        let fade = (walk.tag >> FADE_SHIFT) & FADE_MASK;
        if fade != 0u {
            frame = mix(frame, under, f32(fade) / 31.0);
        }
        frame = min(frame, vec3(1.0));
    }
    if drawn {
        out = vec4(to_linear(frame), color.a);
    }
}
    return out;
}
