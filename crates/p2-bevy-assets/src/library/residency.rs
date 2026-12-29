//! Reuses parsed package data across travel without keeping its images, meshes, clocks or materials alive.
use super::*;

pub(super) type Textures = FxHashMap<(PackageId, usize), Arc<ParsedTexture>>;
const KEEP_BYTES: usize = 64 * 1024 * 1024;
const KEEP_ENTRIES: usize = 2048;

fn retained_size(parsed: &ParsedTexture) -> usize {
    size_of::<ParsedTexture>()
        + parsed.texture.mips.capacity() * size_of::<Mip>()
        + parsed.texture.mips.iter().map(|m| m.data.capacity()).sum::<usize>()
        + parsed.palette.as_ref().map_or(0, |p| p.capacity() * size_of::<[u8; 4]>())
}

fn choose_textures<K: Ord>(mut reads: Vec<(bool, usize, K)>, bytes: usize, entries: usize) -> (Vec<K>, usize) {
    reads.sort_unstable();
    let mut left = bytes;
    let mut keep = Vec::new();
    for (_, cost, key) in reads {
        if keep.len() == entries {
            break;
        }
        if cost <= left {
            left -= cost;
            keep.push(key);
        }
    }
    (keep, bytes - left)
}

impl Game {
    pub fn scene_clone(&self) -> Self {
        let mut game = self.clone();
        game.forget_textures();
        game
    }

    pub fn merge_texture_reads(&mut self, worker: Self) {
        let reads = Arc::make_mut(&mut self.textures);
        for ((id, export), parsed) in Arc::unwrap_or_clone(worker.textures) {
            if let Some(local) = self.loader.id_of(&worker.loader.package(id).package) {
                reads.entry((local, export)).or_insert(parsed);
            }
        }
    }

    pub fn finish_texture_reads(&mut self) -> (usize, usize, usize, usize) {
        let reads = Arc::unwrap_or_clone(std::mem::take(&mut self.textures));
        let mut reused = 0;
        let mut candidates = Vec::with_capacity(reads.len());
        for (&key, parsed) in &reads {
            let from_cache = self.resident.get(&key).is_some_and(|prior| Arc::ptr_eq(prior, parsed));
            reused += usize::from(from_cache);
            let path = &self.loader.package(key.0).path;
            if parsed.texture.lod_set == p2_assets::LOD_SET_LIGHT_MAP
                || path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("fuk")) {
                continue;
            }
            candidates.push((!from_cache, retained_size(parsed), key));
        }
        let (keep, size) = choose_textures(candidates, KEEP_BYTES, KEEP_ENTRIES);
        self.resident = Arc::new(keep.into_iter().map(|key| (key, Arc::clone(&reads[&key]))).collect());
        (reads.len(), reused, self.resident.len(), size)
    }

    /// Numeric ids can differ when a spawn job loaded a package after the scene job started.
    pub fn adopt_scene(&mut self, scene: &Self) {
        self.adopt(scene);
        self.resident = if self.loader.shares_packages(&scene.loader) {
            Arc::clone(&scene.resident)
        } else {
            Arc::new(scene.resident.iter().filter_map(|(&(id, export), parsed)| {
                let local = self.loader.id_of(&scene.loader.package(id).package)?;
                Some(((local, export), Arc::clone(parsed)))
            }).collect())
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_retention_is_bounded_and_prefers_repeat_reads_then_small_exports() {
        let reads = vec![(true, 2, 4), (true, 1, 2), (false, 6, 3), (true, 1, 1), (false, 64, 5)];
        assert_eq!(choose_textures(reads.clone(), 8, 8), (vec![3, 1, 2], 8));
        assert_eq!(choose_textures(reads.clone(), 8, 2), (vec![3, 1], 7));
        assert_eq!(choose_textures(reads.clone(), 3, 8), (vec![1, 2], 2));
        assert_eq!(choose_textures(reads, 0, 0), (vec![], 0));
    }

    #[test]
    fn retained_bytes_count_mip_and_palette_allocations() {
        let mip = Mip { width: 4, height: 2, data: Vec::with_capacity(32) };
        let texture = Texture { format: TextureFormat::P8, palette: None, mips: vec![mip], masked: false, clamp: [false; 2], lod_set: 1, min_lod: 0, animation: None };
        let parsed = ParsedTexture { texture, palette: Some(Vec::with_capacity(256)) };
        assert_eq!(retained_size(&parsed), size_of::<ParsedTexture>() + size_of::<Mip>() + 32 + 1024);
    }
}
