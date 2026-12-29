use super::*;

#[test]
fn slot_numbers_follow_first_use_even_with_duplicates_and_unlit_sections() {
    let [a, b, c, ..] = test_slots().map(|slot| slot.0);
    let sections = [Some(b), None, Some(a), Some(b), Some(c)].map(|lightmap| WorldSection {
        lightmap, mesh: AssetId::default(), material: AssetId::<bevy::pbr::StandardMaterial>::default().untyped(),
        world_from_local: Affine3A::IDENTITY, chunks: Arc::new([]), casts: false, drawn: true, zones: None,
    });
    let table = slots(&WorldDraws { sections: sections.into() });
    assert_eq!(table.into_iter().collect::<Vec<_>>(), [b, a, c]);
}

#[test]
fn one_sampler_rebinds_every_metadata_group_for_its_slab_and_no_other_group() {
    let slots = test_slots();
    let mut current = slots;
    assert!(changed_slabs(&slots, 4, |id| lookup(&current, id)).is_empty());
    current[2].2 = SamplerId::new();
    let dirty = changed_slabs(&slots, 4, |id| lookup(&current, id));
    assert_eq!(dirty, [0]);
    let keys = [(None, None), (None, Some(0)), (None, Some(1)), (None, Some(0))];
    let groups: Vec<_> = affected_groups(&keys, &dirty).map(|(index, _)| index).collect();
    assert_eq!(groups, [1, 3]);
    assert_eq!(changed_slabs(&slots, 1, |id| lookup(&current, id)), [2]);
}

#[test]
fn an_incomplete_slab_keeps_its_bindings_while_the_partial_last_slab_updates() {
    let slots = test_slots();
    let mut current = slots;
    current[0].2 = SamplerId::new();
    current[4].1 = TextureViewId::new();
    let missing = slots[3].0;
    let dirty = changed_slabs(&slots, 4, |id| if id == missing { None } else { lookup(&current, id) });
    assert_eq!(dirty, [1]);
    assert_eq!(changed_slabs(&slots, 4, |id| lookup(&current, id)), [0, 1]);
}

fn test_slots() -> [Slot; 5] {
    std::array::from_fn(|i| (AssetId::Uuid { uuid: Uuid::from_u128(10 - i as u128) }, TextureViewId::new(), SamplerId::new()))
}

fn lookup(slots: &[Slot], id: AssetId<Image>) -> Option<(TextureViewId, SamplerId)> {
    slots.iter().find(|slot| slot.0 == id).map(|&(_, view, sampler)| (view, sampler))
}
