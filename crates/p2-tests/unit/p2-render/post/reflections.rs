use super::*;
use bevy::render::render_resource::FragmentState;

#[test]
fn the_pass_reads_the_pool_records_as_the_lit_shaders_write_them() {
    use crate::gpu::shaders::shader_const;
    let pass = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/reflections.wesl"));
    assert_eq!(shader_const(pass, "BLOOD_RECORD"), shader_const(crate::gpu::shaders::DECAL_SHADERS, "BLOOD_RECORD"));
}

#[test]
fn levels_pick_the_march() {
    assert_eq!(look(0, 5), None);
    assert_eq!(look(2, 0), None);
    let (short, strided, full) = (look(1, 5).expect("a short march"), look(2, 5).expect("a stride of two"), look(3, 10).expect("every pixel"));
    assert_eq!((strided.x, strided.y), (0.5, 2.0));
    assert_eq!((full.x, full.y), (1.0, 1.0));
    assert!(0.0 < short.z && short.z < strided.z && strided.z < full.z);
}

#[test]
fn a_whole_viewport_maps_exactly_and_a_part_maps_back() {
    let target = UVec2::new(1921, 1080);
    let (in_frame, from_frame) = viewport_in_frame(URect::from_corners(UVec2::ZERO, target), target);
    assert_eq!((in_frame, from_frame), (Vec4::new(0.0, 0.0, 1.0, 1.0), Vec4::new(0.0, 0.0, 1.0, 1.0)));
    let (in_frame, from_frame) = viewport_in_frame(URect::new(0, 90, 1920, 990), UVec2::new(1920, 1080));
    let frame_uv = 0.3 * in_frame.w + in_frame.y;
    assert!((frame_uv * from_frame.w + from_frame.y - 0.3).abs() < 1e-6);
    assert!((frame_uv * 1080.0 - (90.0 + 0.3 * 900.0)).abs() < 1e-3);
}

#[test]
fn only_a_prepass_writing_normals_takes_the_class_shader() {
    let with_target = |format| RenderPipelineDescriptor {
        fragment: Some(FragmentState { targets: vec![Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })], ..Default::default() }),
        ..Default::default()
    };
    let mut prepass = with_target(NORMAL_PREPASS_FORMAT);
    write_class_in_prepass(&mut prepass, LayersHeld::InActorShading);
    let fragment = prepass.fragment.expect("a fragment stage");
    assert_eq!(fragment.shader, CLASS_PREPASS_SHADER);
    assert_eq!(fragment.shader_defs.len(), 1);
    let mut main = with_target(TextureFormat::Rgba16Float);
    write_class_in_prepass(&mut main, LayersHeld::Alone);
    assert_ne!(main.fragment.expect("a fragment stage").shader, CLASS_PREPASS_SHADER);
    let mut depth_only = RenderPipelineDescriptor::default();
    write_class_in_prepass(&mut depth_only, LayersHeld::Alone);
    assert!(depth_only.fragment.is_none());
}

#[test]
fn the_pass_tints_blood_as_the_lit_shaders_do() {
    let sheen = |source: &'static str| source.lines().map(str::trim).find(|line| line.starts_with("const BLOOD_SHEEN:")).expect("a blood sheen");
    let lit = sheen(crate::gpu::shaders::DECAL_SHADERS);
    assert_eq!(sheen(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/reflections.wesl"))), lit);
    assert_eq!(sheen(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_look.wesl"))), lit);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(Reflections as "Reflections" in REFLECTIONS_FILE, { clip_from_view, view_from_clip, view_from_world, look, puddles, puddle_count, in_frame, from_frame });
}
