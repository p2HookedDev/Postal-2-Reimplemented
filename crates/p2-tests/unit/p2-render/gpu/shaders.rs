use super::*;
use bevy::render::render_resource::FragmentState;

fn world() -> SkyKey {
    SkyKey { sky: false, mirror: false, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }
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
    let world = SkyKey { sky: false, mirror: true, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false };
    assert!(marked(MeshPipelineKey::BLEND_OPAQUE, world));
    assert!(marked(MeshPipelineKey::BLEND_OPAQUE | MeshPipelineKey::MAY_DISCARD, world));
    assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: false, mirror: false, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }));
    assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: true, mirror: true, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }));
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
    let glass = SkyKey { sky: false, mirror: true, glass: true, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false };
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
fn the_shaders_know_glass_by_its_class_number() {
    let glass = p2_assets::SurfaceClass::TileOrGlass as u8;
    assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/modern.wesl")), "GLASS_CLASS"), f64::from(glass));
}

#[test]
fn a_final_blend_sets_the_main_pass_depth_and_only_the_write_of_a_prepass() {
    use bevy::render::render_resource::{DepthStencilState, TextureFormat, VertexState};
    let depth = |pass: PassState, defs: &[&'static str]| {
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState { shader_defs: defs.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            ..Default::default()
        };
        apply_marks(&mut descriptor, MeshPipelineKey::BLEND_ALPHA, SkyKey { pass, ..world() }, Mark::DECALS);
        descriptor.depth_stencil.map(|depth| (depth.depth_write_enabled, depth.depth_compare))
    };
    let final_blend = PassState { depth_write: Some(true), no_depth_test: true, wire: false };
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
        descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from("CACHED_LAMPS"))
    };
    let coloured = || vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_COLOR.id];
    let bindless: &[&str] = &["BINDLESS"];
    assert!(marked(coloured(), &[], bindless));
    assert!(!marked(vec![Mesh::ATTRIBUTE_POSITION.id], &[], bindless));
    assert!(!marked(coloured(), &["PREPASS_PIPELINE"], bindless));
    assert!(!marked(coloured(), &[], &[]));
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
