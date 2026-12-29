use super::*;
use crate::world::shader_layers::PassState;
use p2_assets::{Depth, FinalBlend, FrameBufferBlending};

#[test]
fn an_actor_is_drawn_by_each_camera_whose_zones_its_box_touches() {
    assert_eq!(sky_and_world(&[54], Some(54)), (true, false));
    assert_eq!(sky_and_world(&[1, 54], Some(54)), (true, true));
    assert_eq!(sky_and_world(&[1], Some(54)), (false, true));
    assert_eq!(sky_and_world(&[], Some(54)), (false, true));
    assert_eq!(sky_and_world(&[1], None), (false, true));
}

#[test]
fn a_box_of_points_holds_every_point() {
    assert_eq!(points_box([[1.0, -2.0, 3.0], [-1.0, 4.0, 0.5]]), Some(([-1.0, -2.0, 0.5], [1.0, 4.0, 3.0])));
    assert_eq!(points_box(std::iter::empty()), None);
    assert_eq!(merged_box(([0.0; 3], [1.0; 3]), ([-1.0, 2.0, 0.5], [0.5, 3.0, 0.5])), ([-1.0, 0.0, 0.0], [1.0, 3.0, 1.0]));
}

fn tested(blending: Blending, frame_buffer: FrameBufferBlending, alpha_ref: Option<u8>) -> RenderState {
    RenderState {
        blending: Some(blending),
        alpha_ref,
        final_blend: Some(FinalBlend { blending: frame_buffer, alpha_ref }),
        depth: Some(Depth { write: true, test: false }),
        two_sided: true,
        ..RenderState::default()
    }
}

fn shown(state: RenderState) -> SectionView {
    SectionView::textured(Handle::default(), Some(MaterialImages { state, ..MaterialImages::default() }))
}

#[test]
fn a_blending_final_blend_keeps_its_alpha_test_beside_its_other_state() {
    for (blending, frame_buffer, mode) in [
        (Blending::Alpha, FrameBufferBlending::AlphaBlend, AlphaMode::Blend),
        (Blending::Additive, FrameBufferBlending::Translucent, AlphaMode::Add),
        (Blending::Modulate, FrameBufferBlending::Modulate, AlphaMode::Multiply),
    ] {
        let cut = shown(tested(blending, frame_buffer, Some(100)));
        let uncut = shown(tested(blending, frame_buffer, None));
        assert_eq!(cut.layers.params.blend_cutoff, 100.5 / 255.0);
        assert_eq!(uncut.layers.params.blend_cutoff, 0.0);
        for section in [&cut, &uncut] {
            assert_eq!(section.alpha_mode, mode);
            assert!(section.two_sided);
            let blend = (frame_buffer != FrameBufferBlending::AlphaBlend).then_some(frame_buffer);
            assert_eq!(section.layers.pass, PassState { blend, depth_write: Some(true), no_depth_test: true, wire: false });
        }
        assert_ne!(cut.material_key(), uncut.material_key());
        assert_ne!(cut.material_key(), shown(tested(blending, frame_buffer, Some(101))).material_key());
    }
}

#[test]
fn sections_sharing_a_sort_order_keep_their_own_colour_equation() {
    let shader = |blend, darken| shown(RenderState { blending: Some(blend), darken, ..Default::default() });
    let mode = |mode| shown(RenderState {
        shader_opacity: true, glow: Some(p2_assets::GlowLayer { diffuse: 1, material: 2, mask: 3 }),
        ..tested(Blending::Alpha, mode, None)
    });
    let alpha = mode(FrameBufferBlending::AlphaBlend);
    let modulated = mode(FrameBufferBlending::AlphaModulate);
    assert!(alpha.layers.premultiplied);
    assert!(!modulated.layers.premultiplied);
    for (a, b) in [
        (shader(Blending::Additive, false), shader(Blending::Brighten, false)),
        (shader(Blending::Modulate, false), shader(Blending::Modulate, true)),
        (alpha, modulated),
    ] {
        assert_eq!(a.alpha_mode, b.alpha_mode);
        assert_ne!(a.layers.pass, b.layers.pass);
        assert_ne!(a.material_key(), b.material_key());
    }
}

#[test]
fn only_texels_above_the_reference_pass_a_blended_alpha_test() {
    for (alpha_ref, first) in [(0u8, Some(1u8)), (127, Some(128)), (254, Some(255)), (255, None)] {
        let cutoff = shown(tested(Blending::Alpha, FrameBufferBlending::AlphaBlend, Some(alpha_ref))).layers.params.blend_cutoff;
        assert_eq!((0..=u8::MAX).find(|&alpha| f32::from(alpha) / 255.0 >= cutoff), first);
    }
}

#[test]
fn an_unblended_section_has_no_second_cutoff() {
    let masked = shown(tested(Blending::Masked, FrameBufferBlending::Overwrite, Some(100)));
    assert_eq!((masked.alpha_mode, masked.layers.params.blend_cutoff), (AlphaMode::Mask(100.5 / 255.0), 0.0));
    let opaque = shown(tested(Blending::Opaque, FrameBufferBlending::Overwrite, Some(100)));
    assert_eq!((opaque.alpha_mode, opaque.layers.params.blend_cutoff), (AlphaMode::Opaque, 0.0));
}

#[test]
fn alpha_bitmaps_and_faded_cutouts_keep_their_implicit_tests_and_depth() {
    for (blending, reference, color_blend) in [(Blending::Alpha, 0, false), (Blending::Masked, 127, true)] {
        let section = shown(RenderState {
            blending: Some(blending), alpha_ref: Some(reference), depth: Some(Depth { write: true, test: true }), color_blend,
            ..RenderState::default()
        });
        assert_eq!(section.alpha_mode, AlphaMode::Blend);
        assert_eq!(section.layers.params.blend_cutoff, (f32::from(reference) + 0.5) / 255.0);
        assert_eq!(section.layers.pass, PassState { blend: None, depth_write: Some(true), no_depth_test: false, wire: false });
    }
}

#[test]
fn a_masked_texture_adds_no_alpha_test_to_a_final_blend_without_one() {
    let state = RenderState { alpha_ref: Some(127), ..tested(Blending::Alpha, FrameBufferBlending::AlphaBlend, None) };
    assert_eq!(shown(state).layers.params.blend_cutoff, 0.0);
}

#[test]
fn a_colour_blend_over_a_masked_final_blend_keeps_its_alpha_test() {
    let section = shown(RenderState { color_blend: true, ..tested(Blending::Masked, FrameBufferBlending::Overwrite, Some(100)) });
    assert_eq!((section.alpha_mode, section.layers.params.blend_cutoff), (AlphaMode::Blend, 100.5 / 255.0));
}

#[test]
fn the_innermost_final_blend_supplies_one_consistent_pass() {
    use p2_assets::{BaseTexture, MaterialWalk, base_texture};
    use p2_package::{Loader, Package};
    use p2_script::{Objects, Source};
    use p2_test_package::{DefaultValue as Value, PackageBuilder, PropertyType as Ty};

    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    for (mode, alpha_ref, expected, cutoff) in [
        (FrameBufferBlending::AlphaBlend, Some(93), AlphaMode::Blend, 93.5 / 255.0),
        (FrameBufferBlending::Translucent, None, AlphaMode::Add, 0.0),
        (FrameBufferBlending::Brighten, None, AlphaMode::Add, 0.0),
        (FrameBufferBlending::Modulate, None, AlphaMode::Multiply, 0.0),
        (FrameBufferBlending::Darken, Some(127), AlphaMode::Multiply, 127.5 / 255.0),
        (FrameBufferBlending::AlphaModulate, Some(0), AlphaMode::Blend, 0.5 / 255.0),
        (FrameBufferBlending::Overwrite, Some(80), AlphaMode::Mask(80.5 / 255.0), 0.0),
        (FrameBufferBlending::Overwrite, None, AlphaMode::Opaque, 0.0),
    ] {
        let mut p = PackageBuilder::new("Paint");
        let texture = p.class("Texture", None);
        let bitmap = p.object(texture, "Solid");
        let blend = p.class("FinalBlend", None);
        for (name, ty) in [
            ("Material", Ty::Object), ("FrameBufferBlending", Ty::Byte), ("AlphaTest", Ty::Bool),
            ("AlphaRef", Ty::Byte), ("ZWrite", Ty::Bool), ("ZTest", Ty::Bool), ("TwoSided", Ty::Bool),
        ] {
            p.property(blend, name, ty, 0);
        }
        let inner = p.object(blend, "Inner");
        let outer = p.object(blend, "Outer");
        for (object, base, mode, reference) in [
            (outer, inner, FrameBufferBlending::Modulate, Some(17)), (inner, bitmap, mode, alpha_ref),
        ] {
            p.default_value(object, "Material", Value::Object(base));
            p.default_value(object, "FrameBufferBlending", Value::Byte(mode.byte()));
            p.default_value(object, "ZWrite", Value::Bool(object == inner));
            p.default_value(object, "ZTest", Value::Bool(object != inner));
            p.default_value(object, "TwoSided", Value::Bool(object == outer));
            if let Some(value) = reference {
                p.default_value(object, "AlphaTest", Value::Bool(true));
                p.default_value(object, "AlphaRef", Value::Byte(value));
            }
        }
        let data = p.bytes();
        let package = Package::parse(&data).unwrap();
        let src = Source { package: &package, data: &data };
        let mut state = RenderState::default();
        let image = base_texture(&mut Objects::new(&loader), src, outer, &mut state, MaterialWalk::Through).unwrap();
        assert_eq!(image, BaseTexture::Texture(bitmap));
        assert_eq!(state.final_blend, Some(FinalBlend { blending: mode, alpha_ref }));
        let view = shown(state);
        assert_eq!(view.alpha_mode, expected);
        assert_eq!(view.layers.params.blend_cutoff, cutoff);
        let blend = (!matches!(mode, FrameBufferBlending::Overwrite | FrameBufferBlending::AlphaBlend)).then_some(mode);
        assert_eq!(view.layers.pass, PassState { blend, depth_write: Some(true), no_depth_test: true, wire: false });
        assert_eq!(view.layers.params.blend.x != 0.0, mode == FrameBufferBlending::Darken);
        assert!(!view.two_sided);
    }
}

#[test]
fn material_alpha_stays_in_byte_space_when_converting_display_rgb() {
    for alpha in [0, 1, 96, 127, 128, 254, 255] {
        let color = Some([128, 0, 255, alpha]);
        let section = shown(RenderState { color, color_blend: true, ..Default::default() });
        assert_eq!(section.tint, [p2_math::display_to_linear(128.0 / 255.0), 0.0, 1.0, f32::from(alpha) / 255.0]);
    }
}
