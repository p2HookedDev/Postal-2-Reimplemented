use super::*;
use bevy::render::render_resource::FragmentState;

#[test]
fn hud_depth_shares_fragment_variants_but_preserves_vertex_and_raster_state() {
    let mut depth = DepthOnlyPipelines::default();
    let mut color = RenderPipelineDescriptor { label: Some("first".into()), fragment: Some(FragmentState::default()), ..Default::default() };
    let id = CachedRenderPipelineId::new;
    depth.register(id(1), &color, |d| {
        assert!(d.fragment.is_none());
        id(10)
    });
    color.label = Some("second".into());
    color.fragment.as_mut().unwrap().shader_defs.push("FRAGMENT_ONLY".into());
    depth.register(id(2), &color, |_| panic!("same depth queued twice"));
    color.vertex.shader_defs.push("SKINNED".into());
    depth.register(id(3), &color, |_| id(11));
    color.primitive.unclipped_depth = true;
    depth.register(id(4), &color, |_| id(12));
    assert_eq!(depth.unique.len(), 3);
    assert_eq!([1, 2, 3, 4].map(|i| depth.by_color[&id(i)].id()), [10, 10, 11, 12]);
}
