use super::*;

#[test]
fn readback_keeps_view_boundaries_and_empty_buckets() {
    let bytes: Vec<_> = [0u32, 1, 0, 0, 0, 0, u32::MAX, 1, 7].into_iter().flat_map(u32::to_le_bytes).collect();
    assert_eq!(counts_by_view(&bytes, 3), [(1, 1), (0, 0), (3, u64::from(u32::MAX) + 8)]);
}

fn section(zones: Option<Vec<u8>>, x: f32, drawn: bool) -> WorldSection {
    WorldSection {
        mesh: AssetId::default(),
        material: AssetId::<Mesh>::default().untyped(),
        world_from_local: Affine3A::from_translation(Vec3::X * x),
        lightmap: None,
        chunks: Arc::new([Chunk { center: Vec3::ZERO, half: Vec3::ONE, first_index: 0, index_count: 3 }]),
        casts: true,
        drawn,
        zones,
    }
}

#[test]
fn candidates_preserve_multi_zone_sections_and_exclude_shadow_only_hidden_and_empty_zones() {
    let sections = Arc::new([
        section(Some(vec![2, 255, 2]), 5.0, true), section(None, 0.0, true), section(Some(vec![32]), -3.0, true),
        section(None, 1.0, false), section(Some(Vec::new()), 2.0, true), section(Some(vec![0]), 3.0, true),
    ]);
    let mut reached = [0; 8];
    reached[7] = 1 << 31;
    reached[1] = 1;
    let sample = Sample { sections, reached, volumes: None, views: Vec::new() };
    let mut candidates = static_candidates(&sample.sections, reached);
    assert_eq!(candidates, [true, true, true, false, false, false]);
    let result = sample.compare(&candidates, false, &[Vec4::X]);
    assert_eq!(result, Comparison { tested: 5, candidates: 3, frustum: 4, visible: 2, missed: 0, first_miss: None });
    candidates[0] = false;
    let wrong = sample.compare(&candidates, false, &[Vec4::X]);
    assert_eq!((wrong.missed, wrong.first_miss), (1, Some(0)));
    assert_eq!(wrong.visible, result.visible);
}

#[test]
fn main_applies_volume_margin_and_full_occlusion_while_child_only_uses_reached_zones() {
    let mut sets = vec![[0; 4]; 256];
    sets[1] = [256, 1, 257, 1];
    sets.extend([[0, 1, 0, 0], [1, 1, 0, 0]]);
    let volumes = WorldZoneVolumes { sets, planes: vec![Vec4::X, Vec4::new(1.0, 0.0, 0.0, -4.0)] };
    let sections: Vec<_> = [-3.0, -2.0, 5.0, 6.0].into_iter().map(|x| section(Some(vec![1]), x, true)).collect();
    let sample = Sample { sections: sections.into(), reached: [u32::MAX; 8], volumes: Some(volumes), views: Vec::new() };
    assert_eq!(sample.compare(&[true; 4], false, &[Vec4::W]).visible, 2);
    assert_eq!(sample.compare(&[true; 4], true, &[Vec4::W]).visible, 4);
}
