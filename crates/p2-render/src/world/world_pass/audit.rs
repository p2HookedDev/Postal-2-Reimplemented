use super::*;
use bevy::tasks::AsyncComputeTaskPool;
use std::sync::{OnceLock, Weak};
use std::time::Instant;

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("P2_VISIBILITY_AUDIT").is_ok_and(|value| value == "1"))
}

#[derive(Default)]
pub(super) struct VisibilityAudit {
    last: Option<Instant>,
    working: Weak<()>,
    sample: Option<Sample>,
}

pub(super) struct Sample {
    sections: Arc<[WorldSection]>,
    reached: [u32; 8],
    volumes: Option<WorldZoneVolumes>,
    views: Vec<(Entity, bool, [Vec4; 6])>,
}

impl VisibilityAudit {
    pub(super) fn reset(&mut self) {
        self.sample = None;
    }

    pub(super) fn begin(&mut self, sections: &Arc<[WorldSection]>, reached: [u32; 8], volumes: Option<&WorldZoneVolumes>) -> Option<&mut Sample> {
        if !enabled() || self.working.strong_count() > 0 || self.last.is_some_and(|at| at.elapsed().as_secs() == 0) {
            return None;
        }
        self.last = Some(Instant::now());
        Some(self.sample.insert(Sample {
            sections: sections.clone(),
            reached,
            volumes: volumes.filter(|v| !v.sets.is_empty()).cloned(),
            views: Vec::new(),
        }))
    }

    pub(super) fn read_counts(&mut self, context: &mut RenderContext<'_, '_>, frame: u32, outputs: &ViewBuffers, buckets: usize) {
        let Some(sample) = self.sample.take() else { return };
        if buckets == 0 || sample.views.is_empty() || sample.views.len() != outputs.pending.len() || outputs.pending.contains(&true) {
            return;
        }
        let size = (sample.views.len() * buckets) as u64 * COUNT_SIZE;
        let buffer = context.render_device().create_buffer(&BufferDescriptor {
            label: Some("world visibility audit"), size, usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let working = Arc::new(());
        self.working = Arc::downgrade(&working);
        let mapped = buffer.clone();
        let encoder = context.command_encoder();
        encoder.copy_buffer_to_buffer(&outputs.counts, 0, &buffer, 0, size);
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
            if let Err(error) = result {
                bevy::log::warn!("visibility audit could not map counts: {error}");
                return;
            }
            AsyncComputeTaskPool::get().spawn(async move {
                let Ok(bytes) = mapped.slice(..).get_mapped_range() else {
                    bevy::log::warn!("visibility audit has no mapped counts");
                    return;
                };
                let counts = counts_by_view(&bytes, buckets);
                drop(bytes);
                mapped.unmap();
                sample.report(frame, &counts);
                drop(working);
            }).detach();
        });
    }
}

fn counts_by_view(bytes: &[u8], buckets: usize) -> Vec<(usize, u64)> {
    bytes.chunks_exact(buckets * 4).map(|view| {
        let records = view.as_chunks::<4>().0.iter().map(|&bytes| u32::from_le_bytes(bytes)).filter(|&n| n != 0);
        records.fold((0, 0), |(groups, chunks), count| (groups + 1, chunks + u64::from(count)))
    }).collect()
}

fn static_candidates(sections: &[WorldSection], reached: [u32; 8]) -> Vec<bool> {
    let mut by_zone = vec![Vec::new(); ZONE_COUNT];
    let mut candidates = vec![false; sections.len()];
    for (index, section) in sections.iter().enumerate().filter(|(_, s)| s.drawn) {
        if let Some(zones) = &section.zones {
            for &zone in zones {
                by_zone[usize::from(zone)].push(index);
            }
        } else {
            candidates[index] = true;
        }
    }
    for (word, mut bits) in reached.into_iter().enumerate() {
        while bits != 0 {
            for &index in &by_zone[word * 32 + bits.trailing_zeros() as usize] {
                candidates[index] = true;
            }
            bits &= bits - 1;
        }
    }
    candidates
}

// Mirrors world_cull.wesl. Portal and antiportal volumes have a one-unit margin.
fn inside(planes: &[Vec4], center: Vec3, extent: Vec3) -> bool {
    !planes.iter().any(|plane| {
        let n = plane.truncate();
        n.dot(center) + n.abs().dot(extent) + plane.w < 0.0
    })
}

fn in_zone(sets: &WorldZoneVolumes, zone: u8, center: Vec3, half: Vec3) -> bool {
    let [first, count, blocked, blockers] = sets.sets[usize::from(zone)];
    let planes = |index: u32| {
        let [start, len, ..] = sets.sets[index as usize];
        &sets.planes[start as usize..(start + len) as usize]
    };
    let extent = half + Vec3::ONE;
    (first..first + count).any(|i| inside(planes(i), center, extent))
        && !(blocked..blocked + blockers).any(|i| inside(planes(i), center, -extent))
}

#[derive(Default, Debug, PartialEq)]
struct Comparison {
    tested: usize,
    candidates: usize,
    frustum: usize,
    visible: usize,
    missed: usize,
    first_miss: Option<usize>,
}

impl Sample {
    pub(super) fn view(&mut self, entity: Entity, child: bool, planes: [Vec4; 6]) {
        self.views.push((entity, child, planes));
    }

    fn compare(&self, candidates: &[bool], child: bool, planes: &[Vec4]) -> Comparison {
        let mut result = Comparison::default();
        for (index, section) in self.sections.iter().enumerate().filter(|(_, s)| s.drawn) {
            result.tested += section.chunks.len();
            if candidates[index] {
                result.candidates += section.chunks.len();
            }
            for chunk in section.chunks.iter() {
                let (center, half) = buffers::world_center_half(&section.world_from_local, chunk);
                if !inside(planes, center, half) {
                    continue;
                }
                result.frustum += 1;
                let visible = section.zones.as_ref().is_none_or(|zones| zones.iter().any(|&zone| {
                    let reached = self.reached[usize::from(zone >> 5)] & (1 << (zone & 31)) != 0;
                    reached && (child || self.volumes.as_ref().is_none_or(|sets| in_zone(sets, zone, center, half)))
                }));
                if visible {
                    result.visible += 1;
                    if !candidates[index] {
                        result.missed += 1;
                        result.first_miss.get_or_insert(index);
                    }
                }
            }
        }
        result
    }

    fn report(self, frame: u32, counts: &[(usize, u64)]) {
        let candidates = static_candidates(&self.sections, self.reached);
        for (slot, (&(entity, child, planes), &(groups, chunks))) in self.views.iter().zip(counts).enumerate() {
            let comparison = self.compare(&candidates, child, &planes);
            let name = if child { "child" } else { "main" };
            bevy::log::info!("world visibility frame {frame} {name} {entity:?} slot {slot}: {} chunks, {} zone candidates, {} inside frustum, {} CPU visible, {chunks} GPU indirect records across {groups} buckets",
                comparison.tested, comparison.candidates, comparison.frustum, comparison.visible);
            if let Some(index) = comparison.first_miss {
                let section = &self.sections[index];
                bevy::log::warn!("world visibility frame {frame} {name} {entity:?}: {} visible chunks absent from zone candidates, first section {index} mesh {:?} zones {:?}", comparison.missed, section.mesh, section.zones);
            }
            if comparison.visible as u64 != chunks {
                bevy::log::warn!("world visibility frame {frame} {name} {entity:?}: CPU and GPU totals differ, check plane boundaries and stale view data");
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/world_pass/audit.rs"]
mod tests;
