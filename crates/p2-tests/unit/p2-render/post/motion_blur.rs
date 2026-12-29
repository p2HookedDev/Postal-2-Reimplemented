use super::*;

#[test]
fn the_new_frame_takes_retails_byte_share_by_frame_time() {
    let bullet_time = p2_handoff::MotionBlur { blur_alpha: 128, alpha: 1.0 };
    assert_eq!(new_frame_share(bullet_time, 1.0 / 60.0), 149.0 / 255.0);
    assert_eq!(new_frame_share(bullet_time, 0.0), 128.0 / 255.0);
    assert_eq!(new_frame_share(bullet_time, 0.1), 1.0);
    assert_eq!(new_frame_share(bullet_time, 0.5), 1.0);
    assert_eq!(new_frame_share(p2_handoff::MotionBlur { blur_alpha: 128, alpha: 0.0 }, 0.0), 1.0);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SceneBlur as "Blur" in FILE, { weight });
}
