use super::*;

#[test]
fn every_view_fits_its_four_bits() {
    for view in DebugView::ALL {
        assert_eq!(view.flag_bits() >> DEBUG_VIEW_SHIFT, u16::from(view as u8));
    }
    assert!((DebugView::ALL.len() as u16) <= 16);
}

#[test]
fn the_shader_reads_the_view_where_it_is_packed() {
    let surface = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl"));
    assert_eq!(crate::gpu::shaders::shader_const(surface, "DEBUG_VIEW_SHIFT"), f64::from(DEBUG_VIEW_SHIFT));
    let views = [
        ("GLASS_VIEW", DebugView::GlassMirror),
        ("SUN_COMPARE_VIEW", DebugView::SunCompare),
        ("CONTACT_VIEW", DebugView::Contact),
        ("DIRECT_VIEW", DebugView::Direct),
    ];
    for (name, view) in views {
        assert_eq!(crate::gpu::shaders::shader_const(surface, name), f64::from(view as u8));
    }
}
