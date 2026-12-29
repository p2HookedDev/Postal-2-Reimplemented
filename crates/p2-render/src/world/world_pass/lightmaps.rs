use super::*;
use indexmap::IndexSet;

type MeshGroupKey = (Option<MeshSlabId>, Option<usize>);
type Slot = (AssetId<Image>, TextureViewId, SamplerId);

pub(super) fn slots(draws: &WorldDraws) -> IndexSet<AssetId<Image>> {
    draws.sections.iter().filter_map(|section| section.lightmap).collect()
}

pub(super) struct LightmapBindings {
    pub(super) keys: Vec<MeshGroupKey>,
    slots: Vec<Slot>,
    slab_size: usize,
}

impl LightmapBindings {
    pub(super) fn new(world: &World, images: &IndexSet<AssetId<Image>>, slab_size: usize, keys: Vec<MeshGroupKey>) -> Option<Self> {
        let gpu = world.resource::<RenderAssets<GpuImage>>();
        let slots = images.iter().map(|&id| {
            let image = gpu.get(id)?;
            Some((id, image.texture_view.id(), image.sampler.id()))
        }).collect::<Option<Vec<_>>>()?;
        Some(Self { keys, slots, slab_size })
    }

    fn images<'a>(&self, world: &'a World) -> Vec<Option<&'a GpuImage>> {
        let images = world.resource::<RenderAssets<GpuImage>>();
        self.slots.iter().map(|&(id, ..)| images.get(id)).collect()
    }

    pub(super) fn bind(&self, world: &World, model: &BindingResource) -> Vec<BindGroup> {
        mesh_bind_groups(world, model, &self.keys, &self.images(world), self.slab_size)
    }

    pub(super) fn refresh(&mut self, world: &World, instances: &StorageBuffer<Vec<MeshUniform>>, groups: &mut [BindGroup]) {
        if self.slots.is_empty() {
            return;
        }
        let gpu = world.resource::<RenderAssets<GpuImage>>();
        let dirty = changed_slabs(&self.slots, self.slab_size, |id| {
            gpu.get(id).map(|image| (image.texture_view.id(), image.sampler.id()))
        });
        if dirty.is_empty() {
            return;
        }
        let Some(model) = instances.binding() else { return };
        let images = self.images(world);
        let (indices, keys): (Vec<_>, Vec<_>) = affected_groups(&self.keys, &dirty).unzip();
        let replacements = mesh_bind_groups(world, &model, &keys, &images, self.slab_size);
        for (index, group) in indices.into_iter().zip(replacements) {
            groups[index] = group;
        }
        for slab in dirty {
            let start = slab * self.slab_size;
            for (slot, image) in self.slots[start..].iter_mut().zip(&images[start..]).take(self.slab_size) {
                let image = image.expect("the slab was complete");
                slot.1 = image.texture_view.id();
                slot.2 = image.sampler.id();
            }
        }
    }
}

// A missing image leaves its slab on the last complete bindings.
fn changed_slabs(slots: &[Slot], size: usize, mut lookup: impl FnMut(AssetId<Image>) -> Option<(TextureViewId, SamplerId)>) -> Vec<usize> {
    let mut dirty = Vec::new();
    for (index, slab) in slots.chunks(size).enumerate() {
        let changed = slab.iter().try_fold(false, |changed, &(id, view, sampler)| {
            let current = lookup(id)?;
            Some(changed || current != (view, sampler))
        });
        if changed == Some(true) {
            dirty.push(index);
        }
    }
    dirty
}

fn affected_groups<'a>(keys: &'a [MeshGroupKey], dirty: &'a [usize]) -> impl Iterator<Item = (usize, MeshGroupKey)> + 'a {
    keys.iter().copied().enumerate().filter(move |(_, (_, slab))| slab.is_some_and(|slab| dirty.binary_search(&slab).is_ok()))
}

#[cfg(test)]
mod tests {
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
}
