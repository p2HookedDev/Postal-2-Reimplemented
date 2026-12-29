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
#[path = "../../../../p2-tests/unit/p2-render/world/world_pass/lightmaps.rs"]
mod tests;
