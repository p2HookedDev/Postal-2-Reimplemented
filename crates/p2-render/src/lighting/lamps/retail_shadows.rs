use bevy::math::Vec3;
use p2_assets::{LightBitmap, LightMap};
use p2_bevy_assets::{from_bevy, to_bevy};
use serde::{Deserialize, Serialize};

/// The section's head: where its cell table starts, how many light maps, two spare words.
pub(super) const SECTION_HEAD_WORDS: usize = 4;
/// A light map's words in the lamp lists: its lumel coordinates as two planes over the world (normal, then offset),
/// where its lamps' entries start, how many, its size in lumels (low and high half), where its sun's entry starts (0
/// for none), then its world plane.
pub(super) const LIGHT_MAP_WORDS: usize = 16;
/// An entry's words: the lamp, its region's first lumel, the region's size, and the texel that lumel sits at.
pub(super) const ENTRY_WORDS: usize = 4;
/// How far from its plane a point still lies on a light map, for a position rebuilt from depth.
pub(super) const PLANE_UNITS: f32 = 2.0;
const SHADOW_WIDTH: u32 = 4096;
const MOST_SHADOW_HEIGHT: u32 = 8192;
/// A region's border of unlit texels, so the filter fades a light out over one lumel past its region as retail's does.
const APRON: u32 = 1;

/// The editor's own shadows of every lamp on every BSP light map, smoothed as retail smooths them: one byte a lumel in
/// `texels`, each light's region placed apart; per light map its place in the world and the lamps with a shadow on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct RetailShadows {
    pub size: [u32; 2],
    pub texels: Vec<u8>,
    maps: Vec<MapRecord>,
    entries: Vec<[u32; ENTRY_WORDS]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct MapRecord {
    planes: [[f32; 4]; 2],
    plane: [f32; 4],
    lumels: [u32; 2],
    low: [f32; 3],
    high: [f32; 3],
    first: u32,
    count: u32,
    sun: Option<u32>,
}

/// What a bitmap's light is to the modern lights: a lamp by its number, a sun, or neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RetailLight {
    Lamp(u32),
    Sun,
    Other,
}

/// The lamp word of a sun's entry: no lamp has it.
const SUN_ENTRY: u32 = u32::MAX;

/// The lamp cell grid the cell table follows: its first corner, a cell's side and the cells along each axis.
pub(super) struct CellGrid {
    pub origin: [f32; 3],
    pub cell: f32,
    pub dims: [u32; 3],
}

impl MapRecord {
    fn of(map: &LightMap, origin: Vec3, first: u32, count: u32) -> Self {
        let at = |point: Vec3| map.lumel(from_bevy(point - origin), 1.0);
        let base = at(Vec3::ZERO);
        let along = [Vec3::X, Vec3::Y, Vec3::Z].map(at);
        let planes = [0, 1].map(|axis| [along[0][axis] - base[axis], along[1][axis] - base[axis], along[2][axis] - base[axis], base[axis]]);
        let world = |unreal: Vec3| Vec3::from(to_bevy(unreal)) + origin;
        let (corner, x, y) = (Vec3::from(map.base), Vec3::from(map.axis_x), Vec3::from(map.axis_y));
        let lumels = map.size.map(|side| u32::try_from(side).unwrap_or(0));
        let corners = [Vec3::ZERO, x * lumels[0] as f32, y * lumels[1] as f32, x * lumels[0] as f32 + y * lumels[1] as f32].map(|offset| world(corner + offset));
        let normal = Vec3::from(to_bevy(x.cross(y))).normalize_or_zero();
        let (low, high) = corners.iter().fold((Vec3::MAX, Vec3::MIN), |(low, high), &point| (low.min(point), high.max(point)));
        Self { planes, plane: normal.extend(-normal.dot(corners[0])).to_array(), lumels, low: low.to_array(), high: high.to_array(), first, count, sun: None }
    }
}

impl RetailShadows {
    /// `light_of` tells what a bitmap's light is; `origin` is where the map's own origin sits in the world.
    pub(super) fn new(maps: &[LightMap], light_of: impl Fn(i32) -> RetailLight, origin: Vec3) -> Self {
        let mut shadows = Self::default();
        let mut regions = Vec::new();
        for map in maps {
            let first = shadows.entries.len() as u32;
            for bitmap in &map.bitmaps {
                if let RetailLight::Lamp(lamp) = light_of(bitmap.light) {
                    shadows.add_entry(&mut regions, lamp, bitmap, map);
                }
            }
            let count = shadows.entries.len() as u32 - first;
            let sun = map.bitmaps.iter().filter(|bitmap| light_of(bitmap.light) == RetailLight::Sun).find_map(|bitmap| shadows.add_entry(&mut regions, SUN_ENTRY, bitmap, map));
            shadows.maps.push(MapRecord { sun, ..MapRecord::of(map, origin, first, count) });
        }
        regions.sort_by_key(|(_, [_, height], _)| std::cmp::Reverse(*height));
        let (mut x, mut y, mut shelf) = (0, 0, 0);
        let mut placed = Vec::with_capacity(regions.len());
        for (entry, [width, height], texels) in regions {
            let [across, down] = [width, height].map(|side| side + 2 * APRON);
            if x + across > SHADOW_WIDTH {
                (x, y, shelf) = (0, y + shelf, 0);
            }
            if y + down > MOST_SHADOW_HEIGHT || across > SHADOW_WIDTH {
                bevy::log::warn_once!("the retail shadows do not fit their texture: some lamps light a surface unshadowed");
                shadows.entries[entry][3] = u32::MAX;
                continue;
            }
            shadows.entries[entry][3] = (x + APRON) | (y + APRON) << 16;
            placed.push(([x + APRON, y + APRON], width, texels));
            (x, shelf) = (x + across, shelf.max(down));
        }
        shadows.size = [SHADOW_WIDTH, (y + shelf).max(1)];
        shadows.texels = vec![0; (shadows.size[0] * shadows.size[1]) as usize];
        for ([left, top], width, texels) in placed {
            for (row, line) in texels.chunks(width.max(1) as usize).enumerate() {
                let start = ((top + row as u32) * SHADOW_WIDTH + left) as usize;
                shadows.texels[start..start + line.len()].copy_from_slice(line);
            }
        }
        shadows
    }

    /// A light's entry with its smoothed region kept to place, and the entry's number; none for a region past its map.
    fn add_entry(&mut self, regions: &mut Vec<(usize, [u32; 2], Vec<u8>)>, lamp: u32, bitmap: &LightBitmap, map: &LightMap) -> Option<u32> {
        let (min, size, texels) = p2_render_cpu::smoothed_shadow(bitmap, map)?;
        let [min, size] = [min, size].map(|pair| pair.map(|side| side as u32));
        regions.push((self.entries.len(), size, texels));
        self.entries.push([lamp, min[0] | min[1] << 16, size[0] | size[1] << 16, 0]);
        Some(self.entries.len() as u32 - 1)
    }

    /// The section for the lamp lists at word `start`: its head, the light maps, their entries, then a table of two
    /// words a cell of `grid` (where its list starts, how long) and the lists of the light maps near each cell.
    pub(super) fn words(&self, start: u32, grid: &CellGrid) -> Vec<u32> {
        if self.maps.is_empty() {
            return Vec::new();
        }
        let entries_start = start + (SECTION_HEAD_WORDS + self.maps.len() * LIGHT_MAP_WORDS) as u32;
        let table_start = entries_start + (self.entries.len() * ENTRY_WORDS) as u32;
        let mut words = vec![table_start, self.maps.len() as u32, 0, 0];
        for map in &self.maps {
            words.extend(map.planes.as_flattened().iter().map(|value| value.to_bits()));
            let entry = |at: u32| entries_start + at * ENTRY_WORDS as u32;
            words.extend([entry(map.first), map.count, map.lumels[0] | map.lumels[1] << 16, map.sun.map_or(0, entry)]);
            words.extend(map.plane.map(f32::to_bits));
        }
        words.extend(self.entries.as_flattened());
        let [across, down, deep] = grid.dims;
        let mut near: Vec<(u32, u32)> = Vec::new();
        for (number, map) in (0u32..).zip(&self.maps).filter(|_| across * down * deep > 0) {
            let cell_of = |point: [f32; 3], grow: f32| [0, 1, 2].map(|axis| ((point[axis] + grow - grid.origin[axis]) / grid.cell).floor().clamp(0.0, (grid.dims[axis].max(1) - 1) as f32) as u32);
            let (first, last) = (cell_of(map.low, -PLANE_UNITS), cell_of(map.high, PLANE_UNITS));
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    near.extend((first[0]..=last[0]).map(|x| ((z * down + y) * across + x, number)));
                }
            }
        }
        near.sort_unstable();
        let cells = (across * down * deep) as usize;
        let lists_start = table_start + 2 * cells as u32;
        let mut table = vec![0; 2 * cells];
        for (at, chunk) in near.chunk_by(|a, b| a.0 == b.0).scan(lists_start, |next, chunk| {
            let at = *next;
            *next += chunk.len() as u32;
            Some((at, chunk))
        }) {
            table[2 * chunk[0].0 as usize..][..2].copy_from_slice(&[at, chunk.len() as u32]);
        }
        words.extend(table);
        words.extend(near.iter().map(|&(_, map)| map));
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight lumels a side over the unreal ground plane: 4 units a lumel along x, 2 along y, from (-12, -2).
    fn map(bitmaps: Vec<LightBitmap>) -> LightMap {
        let mut world_to_light_map = [0.0; 16];
        (world_to_light_map[0], world_to_light_map[5], world_to_light_map[12], world_to_light_map[13]) = (0.25, 0.5, 3.0, 1.0);
        LightMap { texture: 0, surface: 0, zone: 0, offset: [0; 2], size: [8, 8], world_to_light_map, base: [-12.0, -2.0, 0.0], axis_x: [4.0, 0.0, 0.0], axis_y: [0.0, 2.0, 0.0], bitmaps }
    }

    fn lit(light: i32, min: [i32; 2], max: [i32; 2]) -> LightBitmap {
        let rows = max[1] - min[1] + 1;
        LightBitmap { light, bits: vec![0xff; rows as usize], rows, stride: 1, min, max }
    }

    const NO_GRID: CellGrid = CellGrid { origin: [0.0; 3], cell: 1.0, dims: [0; 3] };

    #[test]
    fn a_light_maps_record_places_it_in_the_world() {
        let origin = Vec3::new(10.0, 20.0, 30.0);
        let record = MapRecord::of(&map(Vec::new()), origin, 0, 0);
        let point = Vec3::new(14.0, 20.0, 36.0);
        assert_eq!(record.planes.map(|[x, y, z, w]| Vec3::new(x, y, z).dot(point) + w), [4.0, 4.0]);
        let [x, y, z, w] = record.plane;
        assert_eq!((Vec3::new(x, y, z).abs(), Vec3::new(x, y, z).dot(point) + w), (Vec3::Y, 0.0));
        assert_eq!((record.low, record.high, record.lumels), ([-2.0, 20.0, 28.0], [30.0, 20.0, 44.0], [8, 8]));
    }

    #[test]
    fn each_lamp_region_gets_its_own_place_and_non_lamps_none() {
        let maps = [map(vec![lit(7, [0, 0], [7, 3]), lit(9, [2, 2], [4, 6])]), map(vec![lit(7, [1, 1], [2, 2])])];
        let shadows = RetailShadows::new(&maps, |light| if light == 7 { RetailLight::Lamp(3) } else { RetailLight::Other }, Vec3::ZERO);
        assert_eq!(shadows.maps.iter().map(|map| (map.first, map.count)).collect::<Vec<_>>(), [(0, 1), (1, 1)]);
        let [first, second] = [shadows.entries[0], shadows.entries[1]];
        assert_eq!((first[0], first[1], first[2]), (3, 0, 8 | 4 << 16));
        assert_eq!((second[1], second[2]), (1 | 1 << 16, 2 | 2 << 16));
        let place = |entry: [u32; 4]| [entry[3] & 0xffff, entry[3] >> 16];
        let texel = |[x, y]: [u32; 2]| shadows.texels[(y * shadows.size[0] + x) as usize];
        assert_eq!(place(first), [1, 1], "the tallest region first, past its apron");
        assert_eq!(place(second), [11, 1]);
        assert_eq!([texel(place(first)), texel([0, 0]), texel([9, 1]), texel(place(second))], [254, 0, 0, 254]);
        assert_eq!(shadows.size, [SHADOW_WIDTH, 6]);
    }

    #[test]
    fn the_shaders_read_the_words_as_they_are_laid_out() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_book.wesl"));
        let constant = |name| crate::gpu::shaders::shader_const(shader, name);
        assert_eq!([constant("SECTION_HEAD_WORDS"), constant("LIGHT_MAP_WORDS"), constant("ENTRY_WORDS")], [SECTION_HEAD_WORDS, LIGHT_MAP_WORDS, ENTRY_WORDS].map(|words| words as f64));
        assert_eq!(constant("RETAIL_PLANE_UNITS"), f64::from(PLANE_UNITS));
    }

    #[test]
    fn the_words_point_each_light_map_at_its_entries() {
        let maps = [map(vec![lit(1, [0, 0], [1, 1])]), map(Vec::new()), map(vec![lit(1, [0, 0], [1, 1]), lit(2, [0, 0], [1, 1])])];
        let shadows = RetailShadows::new(&maps, |light| RetailLight::Lamp(light.unsigned_abs()), Vec3::ZERO);
        let words = shadows.words(100, &NO_GRID);
        let entries = 100 + (SECTION_HEAD_WORDS + 3 * LIGHT_MAP_WORDS) as u32;
        let record = |map: usize| (words[SECTION_HEAD_WORDS + map * LIGHT_MAP_WORDS + 8], words[SECTION_HEAD_WORDS + map * LIGHT_MAP_WORDS + 9]);
        assert_eq!([record(0), record(1), record(2)], [(entries, 1), (entries + 4, 0), (entries + 4, 2)]);
        assert_eq!(words[(record(2).0 - 100) as usize + ENTRY_WORDS], 2);
        assert_eq!(words[..2], [entries + 3 * ENTRY_WORDS as u32, 3]);
        assert_eq!(words.len(), SECTION_HEAD_WORDS + 3 * LIGHT_MAP_WORDS + 3 * ENTRY_WORDS);
        assert!(RetailShadows::default().words(100, &NO_GRID).is_empty(), "no light maps, no section");
    }

    #[test]
    fn each_cell_lists_the_light_maps_its_box_reaches() {
        let maps = [map(Vec::new()), LightMap { base: [100.0, -2.0, 0.0], ..map(Vec::new()) }];
        let shadows = RetailShadows::new(&maps, |_| RetailLight::Other, Vec3::ZERO);
        let grid = CellGrid { origin: [-32.0; 3], cell: 32.0, dims: [6, 3, 3] };
        let words = shadows.words(0, &grid);
        let table = words[0] as usize;
        let listed = |[x, y, z]: [u32; 3]| {
            let at = table + 2 * ((z * 3 + y) * 6 + x) as usize;
            let [start, count] = [words[at], words[at + 1]];
            words[start as usize..][..count as usize].to_vec()
        };
        assert_eq!([listed([0, 0, 0]), listed([1, 1, 1]), listed([2, 1, 1])], [vec![0], vec![0], Vec::new()], "the first map's box, grown by the plane's margin");
        assert_eq!([listed([4, 0, 0]), listed([0, 2, 2])], [vec![1], Vec::new()]);
        assert_eq!(words.len(), table + 2 * 6 * 3 * 3 + 2 * 8);
    }

    #[test]
    fn a_light_maps_sun_has_its_own_entry_past_its_lamps() {
        let maps = [map(vec![lit(5, [0, 0], [1, 1]), lit(1, [0, 0], [1, 1]), lit(6, [0, 0], [1, 1])]), map(vec![lit(1, [0, 0], [1, 1])])];
        let light_of = |light| match light {
            1 => RetailLight::Lamp(0),
            5 | 6 => RetailLight::Sun,
            _ => RetailLight::Other,
        };
        let shadows = RetailShadows::new(&maps, light_of, Vec3::ZERO);
        assert_eq!(shadows.maps.iter().map(|map| (map.first, map.count, map.sun)).collect::<Vec<_>>(), [(0, 1, Some(1)), (2, 1, None)], "one sun a light map, the first");
        assert_eq!(shadows.entries[1][0], SUN_ENTRY);
        let words = shadows.words(0, &NO_GRID);
        let entries = (SECTION_HEAD_WORDS + 2 * LIGHT_MAP_WORDS) as u32;
        assert_eq!([words[SECTION_HEAD_WORDS + 11], words[SECTION_HEAD_WORDS + LIGHT_MAP_WORDS + 11]], [entries + ENTRY_WORDS as u32, 0]);
    }
}
