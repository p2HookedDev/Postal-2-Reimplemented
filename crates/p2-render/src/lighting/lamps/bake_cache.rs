use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bevy::math::Vec3;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::atlas::world_triangles;
use super::grid::{ShadowSurface, Sides};
use crate::lighting::actor_light::LightEnvironment;
use crate::world::level_collision::StaticCollision;

const MAGIC: &[u8; 4] = b"P2LB";
const VERSION: u32 = 9;
const KEPT_FILES: usize = 16;

pub(super) struct BakeInputs<'a> {
    pub(super) environment: &'a LightEnvironment,
    pub(super) collision: &'a StaticCollision,
    pub(super) world: &'a [[[f32; 3]; 3]],
    pub(super) surfaces: &'a [ShadowSurface],
    pub(super) origin: Vec3,
    pub(super) side: u32,
}

pub(super) fn folder() -> Option<PathBuf> {
    Some(p2_host::game_dir::game_folder()?.join("bake-cache"))
}

const BAKE_SOURCES: [&str; 15] = [
    include_str!("bake.rs"),
    include_str!("../lamp_size.rs"),
    include_str!("atlas.rs"),
    include_str!("bake_cache.rs"),
    include_str!("book.rs"),
    include_str!("cells.rs"),
    include_str!("grid.rs"),
    include_str!("sky.rs"),
    include_str!("../actor_light/view_model.rs"),
    include_str!("../../world/level_collision.rs"),
    include_str!("../../../../p2-render-cpu/src/lighting.rs"),
    include_str!("../../../../p2-collision/src/lib.rs"),
    include_str!("../../../../p2-collision/src/extent.rs"),
    include_str!("../../../../p2-collision/src/reach.rs"),
    include_str!("../../../../p2-collision/src/tree.rs"),
];

pub(super) fn code_stamp() -> u64 {
    static STAMP: OnceLock<u64> = OnceLock::new();
    *STAMP.get_or_init(|| {
        let mut hash = DefaultHasher::new();
        BAKE_SOURCES.hash(&mut hash);
        hash.finish()
    })
}

fn hash_floats(hash: &mut DefaultHasher, values: &[f32]) {
    values.len().hash(hash);
    hash.write(bytemuck::cast_slice(values));
}

pub(super) fn key(inputs: &BakeInputs, stamp: u64) -> u64 {
    let BakeInputs { environment, collision, world, surfaces, origin, side } = inputs;
    let mut hash = DefaultHasher::new();
    (VERSION, stamp, side).hash(&mut hash);
    let mut lights: Vec<_> = environment.lights.iter().collect();
    lights.sort_unstable_by_key(|&(number, _)| *number);
    format!("{:?}", (lights, &environment.zone_ambients, environment.level_brightness, &environment.sun, &environment.suns)).hash(&mut hash);
    let model = &collision.model;
    (model.nodes.len(), model.zones.len(), model.leaves.len(), collision.lamp_masked.len(), surfaces.len()).hash(&mut hash);
    let origin = origin.to_array();
    for values in [model.points.as_flattened(), model.vectors.as_flattened(), world.as_flattened().as_flattened(), &origin[..], collision.fixtures.as_flattened().as_flattened()] {
        hash_floats(&mut hash, values);
    }
    for node in &model.nodes {
        hash_floats(&mut hash, &node.plane);
    }
    for caster in &collision.lamp_masked {
        hash_floats(&mut hash, &[caster.cut.cutoff]);
        hash_floats(&mut hash, caster.triangles.as_flattened().as_flattened());
    }
    hash_surfaces(&mut hash, surfaces);
    hash.finish()
}

fn hash_surfaces(hash: &mut DefaultHasher, surfaces: &[ShadowSurface]) {
    for surface in surfaces {
        hash_floats(hash, [surface.origin, surface.u, surface.v, surface.normal].as_flattened());
        (surface.size, surface.sides == Sides::Two).hash(hash);
    }
}

pub(super) fn sky_key(collision: &StaticCollision, surfaces: &[ShadowSurface], patches: &[(u32, [u32; 2])], stamp: u64) -> u64 {
    let mut hash = DefaultHasher::new();
    (VERSION, "sky", stamp, patches, collision.meshes.len()).hash(&mut hash);
    for mesh in &collision.meshes {
        hash_floats(&mut hash, mesh.triangles().as_flattened().as_flattened());
    }
    let model = &collision.model;
    model.surfaces.iter().for_each(|surface| surface.poly_flags.hash(&mut hash));
    let (world, _) = world_triangles(collision, Vec3::ZERO, None, &Default::default());
    for values in [model.points.as_flattened(), model.vectors.as_flattened(), world.as_flattened().as_flattened()] {
        hash_floats(&mut hash, values);
    }
    for node in &model.nodes {
        hash_floats(&mut hash, &node.plane);
        (node.surface, node.front, node.back, node.coplanar, node.collision_bound).hash(&mut hash);
    }
    hash_surfaces(&mut hash, surfaces);
    hash.finish()
}

pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    hash.write(bytes);
    hash.finish()
}

fn file(folder: &Path, key: u64) -> PathBuf {
    folder.join(format!("{key:016x}.bake"))
}

pub(super) fn load<T: DeserializeOwned>(folder: &Path, key: u64) -> Option<T> {
    let bytes = std::fs::read(file(folder, key)).ok()?;
    let (stored, rest) = bytes.strip_prefix(MAGIC)?.split_first_chunk::<8>()?;
    let (sum, packed) = rest.split_first_chunk::<8>()?;
    if u64::from_le_bytes(*stored) != key || u64::from_le_bytes(*sum) != checksum(packed) {
        return None;
    }
    postcard::from_bytes(&lz4_flex::decompress_size_prepended(packed).ok()?).ok()
}

pub(super) fn save(folder: &Path, key: u64, baked: &impl Serialize) -> io::Result<()> {
    let packed = lz4_flex::compress_prepend_size(&postcard::to_stdvec(baked).map_err(io::Error::other)?);
    let mut bytes = MAGIC.to_vec();
    bytes.extend(key.to_le_bytes());
    bytes.extend(checksum(&packed).to_le_bytes());
    bytes.extend(packed);
    std::fs::create_dir_all(folder)?;
    let path = file(folder, key);
    let partial = path.with_extension("partial");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(partial, path)?;
    prune(folder);
    Ok(())
}

fn prune(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<_> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
        })
        .collect();
    files.sort_unstable_by_key(|file| std::cmp::Reverse(file.0));
    for (_, old) in files.into_iter().skip(KEPT_FILES) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/bake_cache.rs"]
mod tests;
