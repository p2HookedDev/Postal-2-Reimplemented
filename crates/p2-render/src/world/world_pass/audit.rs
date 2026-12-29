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
mod tests {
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
}
