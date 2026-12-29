use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_pyramid_pass_dispatches_the_tile_and_binds_the_levels_the_shader_declares() {
    let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/screen_ao.wesl"));
    assert_eq!(shader_const(source, "PYRAMID_SIDE"), f64::from(PYRAMID_SIDE));
    assert_eq!(shader_const(source, "PYRAMID_LEVELS"), f64::from(PYRAMID_MIPS));
}

#[test]
fn the_ao_level_sets_slices_steps_and_sky_and_contact_runs_the_pass_alone() {
    assert_eq!(ao_levels(0, 0), None);
    assert_eq!(ao_levels(0, 2), Some(ScreenAo { slices: 0, steps: 0, contact_steps: 12, sky: false }));
    assert_eq!(ao_levels(1, 0), Some(ScreenAo { slices: 1, steps: 4, contact_steps: 0, sky: false }));
    assert_eq!(ao_levels(2, 1), Some(ScreenAo { slices: 2, steps: 4, contact_steps: 8, sky: true }));
    assert_eq!(ao_levels(3, 2), Some(ScreenAo { slices: 2, steps: 6, contact_steps: 12, sky: true }));
}

#[test]
fn only_contact_only_views_can_skip_the_pyramid() {
    for contact in 0..=2 {
        for level in 0..=3 {
            if let Some(ao) = ao_levels(level, contact) {
                assert_eq!(ao.needs_pyramid(), level != 0);
            }
        }
    }
    assert!(ScreenAo { slices: 0, steps: 0, contact_steps: 0, sky: true }.needs_pyramid());
}

#[test]
fn the_contact_shadow_fades_in_as_the_sun_climbs() {
    assert_eq!(contact_strength(0.0), 0.0);
    assert_eq!(contact_strength(1.0), 1.0);
    assert!((contact_strength(0.5 * (CONTACT_FADE_FROM + CONTACT_FADE_TO)) - 0.5).abs() < 1e-5);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(AoParams as "AoParams" in FILE, { sun_view, sun_light, half_size, full_size, slices, steps, contact_steps, sky_on, ao_from, radius, sky_radius });
}
