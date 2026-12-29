use super::*;
use bevy::render::render_resource::FragmentState;

fn world() -> SkyKey {
    SkyKey { sky: false, mirror: false, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: None }
}

#[test]
fn a_material_program_runs_on_just_one_side_of_lighting() {
    for (count, coords, diffuse, specular) in [(0, 0.0, false, false), (0, 3.0, false, false), (3, 2.0, true, false), (3, 3.0, false, true)] {
        let mut layers = ShaderLayers { stage_count: count, ..ShaderLayers::default() };
        layers.specular.w = coords;
        let key = SkyKey::of_layers(false, ModernKey::default(), &layers);
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, key, &[Mark::Stages]);
        assert_eq!(fragment_has(&descriptor, ShaderDef::CombinerStages), diffuse);
        assert_eq!(fragment_has(&descriptor, ShaderDef::SpecularStages), specular);
    }
}

#[test]
fn the_colour_pass_and_stage_role_select_independent_fragment_definitions() {
    let pass = PassState { blend: Some(FrameBufferBlending::AlphaModulate), ..PassState::default() };
    let marks = [Mark::Pass, Mark::SeeThrough, Mark::Stages];
    for (role, stage) in [(StageRole::Diffuse, ShaderDef::CombinerStages), (StageRole::Specular, ShaderDef::SpecularStages)] {
        let key = SkyKey { pass, stages: Some(role), ..world() };
        let mut descriptor = RenderPipelineDescriptor::default();
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_ALPHA, key, &marks);
        assert!(descriptor.fragment.is_none());

        descriptor.fragment = Some(FragmentState::default());
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_ALPHA, key, &marks);
        assert_eq!(descriptor.fragment.unwrap().shader_defs, [ShaderDef::AlphaModulate, stage].map(ShaderDefVal::from));
    }
}

#[test]
fn a_depth_only_pass_tests_staged_diffuse_alpha_but_leaves_other_prepasses_intact() {
    let cut = MeshPipelineKey::MAY_DISCARD;
    for marks in [Mark::WORLD, Mark::DECALS, Mark::ACTOR] {
        for (role, bits, staged) in [
            (Some(StageRole::Diffuse), cut, true),
            (Some(StageRole::Diffuse), MeshPipelineKey::empty(), false),
            (Some(StageRole::Diffuse), cut | MeshPipelineKey::DEFERRED_PREPASS, false),
            (Some(StageRole::Specular), cut, false),
            (None, cut, false),
        ] {
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
            let key = SkyKey { stages: role, ..world() };
            apply_marks(&mut descriptor, bits, key, marks);
            assert_ne!(descriptor.fragment.as_ref().unwrap().shader, CLASS_PREPASS_SHADER);
            descriptor.vertex.shader_defs.push(ShaderDef::PrepassPipeline.into());
            descriptor.fragment = Some(FragmentState::default());
            apply_marks(&mut descriptor, bits, key, marks);
            assert_eq!(descriptor.fragment.as_ref().unwrap().shader == CLASS_PREPASS_SHADER, staged);
            assert_eq!(fragment_has(&descriptor, ShaderDef::CombinerStages), role == Some(StageRole::Diffuse));
        }
    }
}

#[test]
fn a_lit_pipeline_keeps_no_normal_map_def() {
    let defs = ["STANDARD_MATERIAL_NORMAL_MAP", "STANDARD_MATERIAL_NORMAL_MAP_UV_B", "VERTEX_UVS"].map(ShaderDefVal::from).to_vec();
    let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { shader_defs: defs, ..Default::default() }), ..Default::default() };
    unmark_normal_map(&mut descriptor);
    assert_eq!(descriptor.fragment.expect("a fragment stage").shader_defs, [ShaderDefVal::from("VERTEX_UVS")]);
}

#[test]
fn only_an_unblended_world_pipeline_with_the_flag_writes_the_pool_record() {
    let marked = |mesh_key: MeshPipelineKey, key: SkyKey| {
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
        apply_marks(&mut descriptor, mesh_key, key, &[Mark::PoolMirror]);
        descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from("POOL_MIRROR"))
    };
    let world = SkyKey { sky: false, mirror: true, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: None };
    assert!(marked(MeshPipelineKey::BLEND_OPAQUE, world));
    assert!(marked(MeshPipelineKey::BLEND_OPAQUE | MeshPipelineKey::MAY_DISCARD, world));
    assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: false, mirror: false, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: None }));
    assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: true, mirror: true, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: None }));
    for blend in [
        MeshPipelineKey::BLEND_ALPHA,
        MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA,
        MeshPipelineKey::BLEND_MULTIPLY,
        MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE,
    ] {
        assert!(!marked(blend, world));
    }
    let mut normals = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
    normals.vertex.shader_defs.push("PREPASS_PIPELINE".into());
    apply_marks(&mut normals, MeshPipelineKey::BLEND_OPAQUE, world, &[Mark::PoolMirror]);
    assert!(!fragment_has(&normals, ShaderDef::PoolMirror));
    let mut depth_only = RenderPipelineDescriptor::default();
    apply_marks(&mut depth_only, MeshPipelineKey::BLEND_OPAQUE, world, &[Mark::PoolMirror]);
    assert!(depth_only.fragment.is_none());
}

#[test]
fn only_see_through_glass_over_the_depth_and_the_copy_mirrors_and_marks_its_alpha() {
    use bevy::render::render_resource::{BlendState, ColorTargetState, ColorWrites, TextureFormat};
    let marked = |mesh_key: MeshPipelineKey, key: SkyKey| {
        let target = ColorTargetState { format: TextureFormat::Rgba16Float, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL };
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { targets: vec![Some(target)], ..Default::default() }), ..Default::default() };
        mark_glass_mirror(&mut descriptor, mesh_key, key);
        let fragment = descriptor.fragment.expect("a fragment stage");
        let alpha = fragment.targets[0].as_ref().and_then(|target| target.blend).map(|blend| blend.alpha);
        let def = fragment.shader_defs.contains(&ShaderDefVal::from("GLASS_MIRROR"));
        assert_eq!(def, alpha != Some(BlendState::ALPHA_BLENDING.alpha));
        def
    };
    let glass = SkyKey { sky: false, mirror: true, glass: true, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: None };
    let over = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE;
    assert!(marked(over | MeshPipelineKey::BLEND_ALPHA, glass));
    assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA, SkyKey { glass: false, ..glass }));
    assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA, SkyKey { sky: true, ..glass }));
    assert!(marked(over | MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, glass));
    assert!(!marked(over | MeshPipelineKey::BLEND_OPAQUE, glass));
    let see_through = |blend: MeshPipelineKey| {
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
        mark_glass_mirror(&mut descriptor, over | blend, glass);
        descriptor.fragment.is_some_and(|fragment| fragment.shader_defs.contains(&ShaderDefVal::from("P2_SEE_THROUGH")))
    };
    assert!(see_through(MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA) && !see_through(MeshPipelineKey::BLEND_ALPHA));
    assert!(!marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_ALPHA, glass));
    assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA | MeshPipelineKey::from_msaa_samples(4), glass));
}

#[test]
fn a_framebuffer_mode_replaces_the_blend_of_its_own_main_pipeline_and_added_glass_keeps_its_mark() {
    const ALPHA: MeshPipelineKey = MeshPipelineKey::BLEND_ALPHA;
    const PREMULTIPLIED: MeshPipelineKey = MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA;
    const MULTIPLY: MeshPipelineKey = MeshPipelineKey::BLEND_MULTIPLY;
    let sent = |marks: &[Mark], bits: MeshPipelineKey, key: SkyKey, vertex: &[&'static str]| {
        let mut descriptor = blended_descriptor();
        descriptor.vertex.shader_defs = vertex.iter().map(|&def| ShaderDefVal::from(def)).collect();
        apply_marks(&mut descriptor, bits | MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE, key, marks);
        let blend = *target_blend(&mut descriptor).expect("a blended target");
        (blend, descriptor.fragment.expect("a fragment stage").shader_defs)
    };
    let keep = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    let mark = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::DstAlpha, operation: BlendOperation::Subtract };
    let over = BlendState::ALPHA_BLENDING.alpha;
    let modes = [
        (FrameBufferBlending::Translucent, PREMULTIPLIED, "P2_ADDITIVE", BlendFactor::One, BlendFactor::One, keep),
        (FrameBufferBlending::Brighten, PREMULTIPLIED, "P2_BRIGHTEN", BlendFactor::One, BlendFactor::OneMinusSrc, keep),
        (FrameBufferBlending::Darken, MULTIPLY, "P2_DARKEN", BlendFactor::Zero, BlendFactor::OneMinusSrc, keep),
        (FrameBufferBlending::Modulate, MULTIPLY, "P2_MODULATE", BlendFactor::Dst, BlendFactor::Src, keep),
        (FrameBufferBlending::AlphaModulate, ALPHA, "P2_ALPHA_MODULATE", BlendFactor::One, BlendFactor::OneMinusSrcAlpha, over),
    ];
    let special = |def: &ShaderDefVal| ["GLASS_MIRROR", "P2_SEE_THROUGH"].into_iter().chain(modes.map(|mode| mode.2)).any(|name| *def == ShaderDefVal::from(name));
    for (list, marks) in [("world", Mark::WORLD), ("actor", Mark::ACTOR), ("terrain layer", Mark::TERRAIN_LAYER), ("decals", Mark::DECALS)] {
        for (mode, own, def, src_factor, dst_factor, alpha) in modes {
            for (sky, glass) in [(false, false), (false, true), (true, true)] {
                let ordinary = SkyKey { sky, mirror: true, glass, ..world() };
                let key = SkyKey { pass: PassState { blend: Some(mode), ..PassState::default() }, ..ordinary };
                let (blend, defs) = sent(marks, own, key, &[]);
                let marked = list == "world" && glass && !sky && own == PREMULTIPLIED;
                let color = BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add };
                assert_eq!(blend, BlendState { color, alpha: if marked { mark } else { alpha } }, "{list} {mode:?} sky {sky} glass {glass}");
                let expected = [def, "GLASS_MIRROR", "P2_SEE_THROUGH"].map(ShaderDefVal::from);
                assert_eq!(defs.into_iter().filter(special).collect::<Vec<_>>(), expected[..if marked { 3 } else { 1 }], "{list} {mode:?} sky {sky} glass {glass}");
                for bits in [MeshPipelineKey::BLEND_OPAQUE, ALPHA, PREMULTIPLIED, MULTIPLY] {
                    let prepass: &[&str] = &["PREPASS_PIPELINE"];
                    assert_eq!(sent(marks, bits, key, prepass), sent(marks, bits, ordinary, prepass), "{list} {mode:?} prepass");
                    if bits != own {
                        assert_eq!(sent(marks, bits, key, &[]), sent(marks, bits, ordinary, &[]), "{list} {mode:?} over {bits:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_shaders_know_glass_by_its_class_number() {
    let glass = p2_assets::SurfaceClass::TileOrGlass as u8;
    assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/modern.wesl")), "GLASS_CLASS"), f64::from(glass));
}

fn blended_descriptor() -> RenderPipelineDescriptor {
    use bevy::render::render_resource::{ColorTargetState, ColorWrites, DepthStencilState, TextureFormat};
    let target = ColorTargetState { format: TextureFormat::Rgba16Float, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL };
    RenderPipelineDescriptor {
        fragment: Some(FragmentState { targets: vec![Some(target)], ..Default::default() }),
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        ..Default::default()
    }
}

#[test]
fn alpha_bitmaps_keep_depth_and_source_alpha_in_both_world_pipelines() {
    let pass = PassState { depth_write: Some(true), ..Default::default() };
    let modern = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE;
    for extra in [MeshPipelineKey::empty(), modern] {
        let mut descriptor = blended_descriptor();
        let key = SkyKey { pass, mirror: extra == modern, ..world() };
        let bits = MeshPipelineKey::BLEND_ALPHA | extra;
        apply_marks(&mut descriptor, bits, key, Mark::WORLD);
        assert_eq!(target_blend(&mut descriptor).copied(), Some(BlendState::ALPHA_BLENDING));
        assert!(fragment_has(&descriptor, ShaderDef::BlendWritesDepth));
        assert!(!fragment_has(&descriptor, ShaderDef::GlassMirror));
        let depth = descriptor.depth_stencil.unwrap();
        assert_eq!(depth.depth_write_enabled, Some(true));
        assert_eq!(depth.depth_compare, Some(CompareFunction::GreaterEqual));
    }
}

#[test]
fn only_a_depth_writing_straight_world_blend_keeps_clear_fragments() {
    let alpha = MeshPipelineKey::BLEND_ALPHA;
    for (mode, blend, write, expected) in [
        (alpha, None, None, false),
        (alpha, None, Some(false), false),
        (alpha, None, Some(true), true),
        (alpha, Some(FrameBufferBlending::AlphaModulate), Some(true), false),
        (MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, None, Some(true), false),
        (MeshPipelineKey::BLEND_OPAQUE, None, Some(true), false),
    ] {
        let key = SkyKey { pass: PassState { blend, depth_write: write, ..Default::default() }, ..world() };
        for prepass in [false, true] {
            let mut descriptor = blended_descriptor();
            if prepass {
                descriptor.vertex.shader_defs.push(ShaderDef::PrepassPipeline.into());
            }
            apply_marks(&mut descriptor, mode, key, Mark::WORLD);
            assert_eq!(fragment_has(&descriptor, ShaderDef::BlendWritesDepth), expected && !prepass);
        }
    }
}

#[test]
fn a_final_blend_sets_the_main_pass_depth_and_only_the_write_of_a_prepass() {
    let depth = |pass: PassState, defs: &[&'static str]| {
        let mut descriptor = blended_descriptor();
        descriptor.vertex.shader_defs = defs.iter().map(|&def| ShaderDefVal::from(def)).collect();
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_ALPHA, SkyKey { pass, ..world() }, Mark::DECALS);
        descriptor.depth_stencil.map(|depth| (depth.depth_write_enabled, depth.depth_compare))
    };
    let final_blend = PassState { depth_write: Some(true), no_depth_test: true, wire: false, blend: None };
    assert_eq!(depth(final_blend, &[]), Some((Some(true), Some(CompareFunction::Always))));
    assert_eq!(depth(final_blend, &["PREPASS_PIPELINE"]), Some((Some(true), Some(CompareFunction::GreaterEqual))));
    assert_eq!(depth(PassState::default(), &[]), Some((Some(false), Some(CompareFunction::GreaterEqual))));
}

#[test]
fn only_a_main_pipeline_that_may_discard_over_a_depth_prepass_leaves_the_depth_alone() {
    use bevy::render::render_resource::{CompareFunction, DepthStencilState, TextureFormat, VertexState};
    let writes = |mesh_key: MeshPipelineKey, key: SkyKey, defs: &[&'static str]| {
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState { shader_defs: defs.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            ..Default::default()
        };
        test_depth_early(&mut descriptor, mesh_key, key);
        descriptor.depth_stencil.and_then(|depth| depth.depth_write_enabled) == Some(true)
    };
    let world = world();
    let prepass = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_OPAQUE;
    assert!(!writes(prepass | MeshPipelineKey::MAY_DISCARD, world, &[]));
    assert!(!writes(prepass | MeshPipelineKey::VISIBILITY_RANGE_DITHER, world, &[]));
    assert!(writes(prepass, world, &[]));
    assert!(writes(MeshPipelineKey::BLEND_OPAQUE | MeshPipelineKey::MAY_DISCARD, world, &[]));
    assert!(writes(prepass | MeshPipelineKey::MAY_DISCARD, world, &["PREPASS_PIPELINE"]));
    assert!(writes(prepass | MeshPipelineKey::MAY_DISCARD, SkyKey { sky: true, ..world }, &[]));
    assert!(writes(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE | MeshPipelineKey::MAY_DISCARD, world, &[]));
}

#[test]
fn only_the_world_cameras_opaque_and_masked_surfaces_read_the_screen_sun_and_blended_ones_probe_it() {
    use bevy::render::render_resource::VertexState;
    let world = world();
    let both =MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_OPAQUE;
    let bindless: &[&str] = &["BINDLESS"];
    let marked = |mesh_key: MeshPipelineKey, key: SkyKey, vertex: &[&'static str], fragment: &[&'static str]| {
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState { shader_defs: vertex.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
            fragment: Some(FragmentState { shader_defs: fragment.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() }),
            ..Default::default()
        };
        apply_marks(&mut descriptor, mesh_key, key, &[Mark::ScreenSun(Prepassed::Own)]);
        descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from(ShaderDef::ScreenSun))
    };
    assert!(marked(both, world, &[], bindless));
    assert!(marked(both | MeshPipelineKey::MAY_DISCARD, world, &[], bindless));
    assert!(!marked(both, world, &[], &[]));
    assert!(!marked(both, world, &["PREPASS_PIPELINE"], bindless));
    assert!(!marked(both, SkyKey { sky: true, ..world }, &[], bindless));
    assert!(!marked(both, SkyKey { pass: PassState { depth_write: Some(false), ..world.pass }, ..world }, &[], bindless));
    assert!(!marked(both, SkyKey { pass: PassState { no_depth_test: true, ..world.pass }, ..world }, &[], bindless));
    assert!(!marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_OPAQUE, world, &[], bindless));
    assert!(!marked(both | MeshPipelineKey::from_msaa_samples(4), world, &[], bindless));
    assert!(marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_ALPHA, world, &[], bindless));
    let probed = |mesh_key: MeshPipelineKey| {
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { shader_defs: vec![ShaderDef::Bindless.into()], ..Default::default() }), ..Default::default() };
        apply_marks(&mut descriptor, mesh_key, world, &[Mark::ScreenSun(Prepassed::Own)]);
        let defs = &descriptor.fragment.expect("a fragment stage").shader_defs;
        defs.iter().filter(|&def| *def == ShaderDefVal::from(ShaderDef::ScreenProbed)).count()
    };
    assert_eq!([probed(both), probed(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_ALPHA)], [0, 1], "a blended draw probes the prepass, once");
}

#[test]
fn one_sided_opaque_actors_and_any_terrain_layer_over_the_prepass_read_the_screen_sun() {
    use bevy::render::render_resource::{Face, PrimitiveState};
    let marked = |marks: &[Mark], mesh_key: MeshPipelineKey, cull_mode: Option<Face>| {
        let mut descriptor = RenderPipelineDescriptor {
            primitive: PrimitiveState { cull_mode, ..Default::default() },
            fragment: Some(FragmentState { shader_defs: vec![ShaderDef::Bindless.into()], ..Default::default() }),
            ..Default::default()
        };
        apply_marks(&mut descriptor, mesh_key, world(), marks);
        fragment_has(&descriptor, ShaderDef::ScreenSun)
    };
    let prepassed = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS;
    let opaque = prepassed | MeshPipelineKey::BLEND_OPAQUE;
    assert!(marked(Mark::ACTOR, opaque, Some(Face::Back)));
    assert!(!marked(Mark::ACTOR, opaque, None));
    assert!(!marked(Mark::ACTOR, prepassed | MeshPipelineKey::BLEND_ALPHA, Some(Face::Back)));
    assert!(marked(Mark::TERRAIN_LAYER, prepassed | MeshPipelineKey::BLEND_ALPHA, None));
    assert!(marked(Mark::TERRAIN_LAYER, opaque, None));
}

#[test]
fn only_a_bindless_main_pipeline_over_coloured_vertices_reads_the_cached_lamps() {
    use bevy::mesh::{MeshAttributeCompressionFlags, MeshVertexAttributeId, MeshVertexBufferLayout, VertexBufferLayout};
    use bevy::render::render_resource::VertexState;
    use std::sync::Arc;
    let marked = |attributes: Vec<MeshVertexAttributeId>, vertex: &[&'static str], fragment: &[&'static str]| {
        let layout = MeshVertexBufferLayoutRef(Arc::new(MeshVertexBufferLayout::new(attributes, VertexBufferLayout::default(), MeshAttributeCompressionFlags::empty())));
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState { shader_defs: vertex.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
            fragment: Some(FragmentState { shader_defs: fragment.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() }),
            ..Default::default()
        };
        mark_cached_lamps(&mut descriptor, &layout);
        [ShaderDef::CachedLamps, ShaderDef::LampChart].map(|def| fragment_has(&descriptor, def))
    };
    let coloured = || vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_COLOR.id];
    let bindless: &[&str] = &["BINDLESS"];
    assert_eq!(marked(coloured(), &[], bindless), [true, false]);
    assert_eq!(marked(vec![Mesh::ATTRIBUTE_POSITION.id], &[], &["BINDLESS", "COMBINER_STAGES"]), [false, false]);
    assert_eq!(marked(coloured(), &["PREPASS_PIPELINE"], bindless), [false, false]);
    assert_eq!(marked(coloured(), &[], &[]), [false, false]);
    for (defs, cached) in [(&["BINDLESS", "COMBINER_STAGES"][..], true), (&["COMBINER_STAGES"][..], false)] {
        assert_eq!(marked(coloured(), &[], defs), [cached, true]);
        assert_eq!(marked(coloured(), &["PREPASS_PIPELINE"], defs), [false, true]);
    }
}

#[test]
fn only_a_debug_view_compiles_the_debug_views() {
    let marked = |debug_views: bool| {
        let key = SkyKey::of_modern(false, ModernKey { mirror: true, debug_views });
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_OPAQUE, key, &[Mark::DebugViews]);
        descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from(ShaderDef::DebugViews))
    };
    assert!(marked(true));
    assert!(!marked(false));
}
