use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use bevy::asset::AssetId;
use bevy::ecs::prelude::{DetectChanges, Entity, Local, Res, Resource, World};
use bevy::mesh::Mesh;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::mesh::{RenderMesh, allocator::MeshAllocator};
use bevy::render::render_asset::{ExtractedAssets, RenderAssets};
use bevy::render::renderer::RenderQueue;
use p2_handoff::ObjectId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::level_collision::MaskedCaster;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CasterGroup {
    Solid,
    Masked(usize),
    Fixtures,
}

#[derive(Default, Clone)]
pub(crate) struct RemovedCasters {
    pub(crate) count: usize,
    spans: FxHashMap<CasterGroup, BTreeSet<(usize, usize)>>,
}

impl RemovedCasters {
    pub(crate) fn remaining<'a, T>(&'a self, group: CasterGroup, values: &'a [T]) -> impl Iterator<Item = &'a T> {
        let spans = self.spans.get(&group).into_iter().flatten().copied();
        let mut start = 0;
        spans.chain(std::iter::once((values.len(), values.len()))).flat_map(move |(from, to)| {
            let kept = &values[start..from];
            start = to;
            kept
        })
    }

    fn remove(&mut self, parts: &PlacedParts, bsp_masks: usize) {
        self.count += 1;
        for (group, range) in &parts.casters {
            let key = match group {
                CasterGroup::Masked(index) => CasterGroup::Masked(bsp_masks + index),
                other => *other,
            };
            self.spans.entry(key).or_default().insert((range.start, range.end));
        }
    }
}

#[derive(Resource, Default)]
pub struct FixedPlacements {
    owners: FxHashMap<ObjectId, PlacedParts>,
    bsp_masks: usize,
    pub(crate) removed: Arc<RemovedCasters>,
}

#[derive(Default)]
struct PlacedParts {
    entities: Vec<Entity>,
    batches: Vec<(AssetId<Mesh>, Range<u32>)>,
    casters: Vec<(CasterGroup, Range<usize>)>,
}

impl FixedPlacements {
    pub fn append_masks(&mut self, level: &mut Vec<MaskedCaster>, meshes: Vec<MaskedCaster>) {
        self.bsp_masks = level.len();
        level.extend(meshes);
    }

    pub(super) fn caster(&mut self, actor: ObjectId, group: CasterGroup, span: Range<usize>) {
        if !span.is_empty() {
            self.owners.entry(actor).or_default().casters.push((group, span));
        }
    }

    pub(super) fn entity(&mut self, actor: ObjectId, entity: Entity) {
        self.owners.entry(actor).or_default().entities.push(entity);
    }

    pub(super) fn batch(&mut self, actor: ObjectId, mesh: AssetId<Mesh>, vertices: Range<u32>) {
        if !vertices.is_empty() {
            self.owners.entry(actor).or_default().batches.push((mesh, vertices));
        }
    }
}

#[derive(Resource, Default, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct RemovedVertices(pub Arc<FxHashMap<AssetId<Mesh>, Vec<Range<u32>>>>);

pub fn retire_fixed(world: &mut World, actors: impl IntoIterator<Item = ObjectId>) {
    let Some(mut placements) = world.get_resource_mut::<FixedPlacements>() else { return };
    let removed: Vec<_> = actors.into_iter().filter_map(|actor| placements.owners.remove(&actor)).collect();
    let base = placements.bsp_masks;
    for parts in removed.iter().filter(|parts| !parts.casters.is_empty()) {
        Arc::make_mut(&mut placements.removed).remove(parts, base);
    }
    for parts in removed {
        for entity in parts.entities {
            if let Ok(entity) = world.get_entity_mut(entity) {
                entity.despawn();
            }
        }
        if !parts.batches.is_empty() {
            let mut hidden = world.get_resource_or_init::<RemovedVertices>();
            let batches = Arc::make_mut(&mut hidden.0);
            for (id, vertices) in parts.batches {
                batches.entry(id).or_default().push(vertices);
            }
        }
    }
}

pub(super) fn remove_vertices(
    removed: Res<RemovedVertices>,
    uploads: Res<ExtractedAssets<RenderMesh>>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    queue: Res<RenderQueue>,
    mut pending: Local<FxHashSet<AssetId<Mesh>>>,
) {
    if removed.is_changed() {
        pending.clear();
        pending.extend(removed.0.keys().copied());
    } else if !removed.0.is_empty() {
        pending.extend(uploads.added.iter().filter(|id| removed.0.contains_key(*id)).copied());
    }
    if pending.is_empty() {
        return;
    }
    pending.retain(|id| {
        let (Some(mesh), Some(slice)) = (meshes.get(*id), allocator.mesh_vertex_slice(id)) else { return true };
        let stride = mesh.layout.0.layout().array_stride;
        for range in &removed.0[id] {
            if range.end > mesh.vertex_count || range.end > slice.range.len() as u32 {
                bevy::log::warn_once!("the batch for {id:?} no longer contains vertices {range:?}");
                continue;
            }
            let offset = u64::from(slice.range.start + range.start) * stride;
            let Some(size) = std::num::NonZeroU64::new(range.len() as u64 * stride) else { continue };
            let Some(mut view) = queue.write_buffer_with(slice.buffer, offset, size) else { return true };
            view.slice(..).fill(0);
        }
        false
    });
}
