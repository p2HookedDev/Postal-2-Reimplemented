use bevy::asset::Handle;
use p2_render_cpu::MeshLight;
use rustc_hash::FxHashMap;

use super::super::LampJobResult;
use super::super::atlas::lamp_bake;
use super::super::book::{BookData, BookHeader, LampRecord};
use super::super::sky::SkyBake;
use super::*;
use crate::world::level_collision::{FixedCut, MaskedCaster};

const TRIANGLES: [[[f32; 3]; 3]; 2] = [[[0.0; 3], [64.0, 0.0, 0.0], [0.0, 64.0, 0.0]], [[0.0, 0.0, 32.0], [64.0, 0.0, 32.0], [0.0, 64.0, 32.0]]];

fn baked() -> LampJobResult {
    let bake = lamp_bake(&TRIANGLES, TRIANGLES.len(), &[], &[Some(([10.0, 10.0, 16.0], 128.0)), None]);
    LampJobResult {
        lights: Vec::new(),
        zones: vec![vec![1, 3], Vec::new()],
        bake: Some(bake),
        book: BookData {
            header: BookHeader { grid_origin: Vec3::new(0.25, -1.0, 3.5), lamp_count: 2, cells_start: 7, ..BookHeader::default() },
            records: vec![LampRecord { radius: 3.5, ..LampRecord::default() }; 2],
            zone_masks: vec![[11, 0, 0, 0, 0, 0, 0, 0], [u32::MAX; 8]],
            lists: vec![1, u32::MAX, 7],
        },
        listed: "cells of 128 units".to_owned(),
        patches: vec![(0, [0, 0]), (2, [8, 16])],
    }
}

fn temp_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("p2-bake-cache-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

#[test]
fn a_saved_bake_loads_byte_for_byte() {
    let folder = temp_folder("round-trip");
    let original = baked();
    save(&folder, 42, &original).unwrap();
    let mut loaded = load::<LampJobResult>(&folder, 42).unwrap();
    assert_eq!(postcard::to_stdvec(&loaded).unwrap(), postcard::to_stdvec(&original).unwrap());
    let bake = loaded.bake.as_mut().unwrap();
    bake.restore(&TRIANGLES, TRIANGLES.len(), &[]);
    assert_eq!(bake.vertices, original.bake.as_ref().unwrap().vertices);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_stamp_covers_the_collision_code_the_bakes_call_and_the_face_caster_ranges() {
    for name in ["light_zones", "point_zone", "point_solid", "line_check_node", "line_check_at", "terrain_line_check", "along", "reaches_sky", "lamp_bake", "meets_face"] {
        let defined = format!("fn {name}");
        assert!(BAKE_SOURCES.iter().any(|source| source.contains(&defined)), "{name}");
    }
}

#[test]
fn a_sky_bake_survives_postcard() {
    let sky = SkyBake { size: [4096, 32], texels: (0..=255).cycle().take(4096 * 32).collect() };
    let loaded: SkyBake = postcard::from_bytes(&postcard::to_stdvec(&sky).unwrap()).unwrap();
    assert_eq!((loaded.size, loaded.texels), (sky.size, sky.texels));
}

#[test]
fn the_sky_key_follows_its_inputs() {
    let setup = Setup::new();
    let sky = |surfaces: &[ShadowSurface], patches: &[(u32, [u32; 2])], stamp| sky_key(&setup.collision, surfaces, patches, stamp);
    let base = sky(&setup.surfaces, &[(0, [0, 0])], setup.stamp);
    assert_eq!(sky(&setup.surfaces, &[(0, [0, 0])], setup.stamp), base);
    assert_ne!(sky(&setup.surfaces, &[(0, [8, 0])], setup.stamp), base);
    assert_ne!(sky(&[], &[(0, [0, 0])], setup.stamp), base);
    assert_ne!(sky(&setup.surfaces, &[(0, [0, 0])], 1001), base);
}

#[test]
fn a_damaged_or_foreign_file_is_a_miss() {
    let folder = temp_folder("damage");
    save(&folder, 7, &baked()).unwrap();
    let path = file(&folder, 7);
    let bytes = std::fs::read(&path).unwrap();
    let mut flipped = bytes.clone();
    flipped[bytes.len() / 2] ^= 0x10;
    for damaged in [flipped, bytes[..bytes.len() - 3].to_vec(), bytes[..10].to_vec(), Vec::new()] {
        std::fs::write(&path, damaged).unwrap();
        assert!(load::<LampJobResult>(&folder, 7).is_none());
    }
    std::fs::write(file(&folder, 8), &bytes).unwrap();
    assert!(load::<LampJobResult>(&folder, 8).is_none());
    assert!(load::<LampJobResult>(&folder, 9).is_none());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_folder_keeps_only_the_newest_files() {
    let folder = temp_folder("bounded");
    for key in 0..KEPT_FILES as u64 + 3 {
        save(&folder, key, &baked()).unwrap();
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), KEPT_FILES);
    std::fs::remove_dir_all(folder).unwrap();
}

struct Setup {
    environment: LightEnvironment,
    collision: StaticCollision,
    world: Vec<[[f32; 3]; 3]>,
    surfaces: Vec<ShadowSurface>,
    origin: Vec3,
    side: u32,
    stamp: u64,
}

impl Setup {
    fn new() -> Self {
        let light = MeshLight { brightness: 64.0, radius: 32.0, ..MeshLight::default() };
        let environment = LightEnvironment { lights: FxHashMap::from_iter([(3, light), (9, light)]), zone_ambients: vec![[0.1; 3]; 2], level_brightness: 1.0, suns: Vec::new(), zone_suns: Vec::new(), sun: None, terrain: Vec::new() };
        let collision = StaticCollision {
            model: p2_assets::Model::default(),
            terrains: Vec::new(),
            meshes: Vec::new(),
            mesh_set: p2_collision::MeshSet::default(),
            solid_meshes: Vec::new(),
            solid_set: p2_collision::MeshSet::default(),
            lamp_casters: Vec::new(),
            bsp_opaque: Default::default(),
            lamp_masked: vec![MaskedCaster {
                cut: FixedCut { switch: None, image: Handle::default(), cutoff: 0.5, uv: Vec::new(), stage_size: None },
                triangles: vec![[[0.0; 5], [1.0; 5], [2.0; 5]]],
            }],
            fixtures: Vec::new(),
        };
        let surface = ShadowSurface { origin: [0.0; 3], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0], normal: [0.0, 0.0, 1.0], size: [16, 8], sides: Sides::One };
        Self { environment, collision, world: TRIANGLES.to_vec(), surfaces: vec![surface], origin: Vec3::ZERO, side: 4096, stamp: 1000 }
    }

    fn key(&self) -> u64 {
        let inputs = BakeInputs {
            environment: &self.environment,
            collision: &self.collision,
            world: &self.world,
            surfaces: &self.surfaces,
            origin: self.origin,
            side: self.side,
        };
        key(&inputs, self.stamp)
    }
}

#[test]
fn every_input_changes_the_key() {
    let base = Setup::new().key();
    assert_eq!(Setup::new().key(), base);
    let changes: [fn(&mut Setup); 15] = [
        |setup| setup.collision.fixtures.push([[0.0; 3], [8.0; 3]]),
        |setup| setup.environment.lights.get_mut(&3).unwrap().radius = 33.0,
        |setup| setup.environment.lights.get_mut(&9).unwrap().location.x = 1.0,
        |setup| setup.environment.level_brightness = 0.5,
        |setup| setup.environment.zone_ambients[1][2] = 0.2,
        |setup| setup.environment.suns.push(MeshLight::default()),
        |setup| setup.collision.lamp_masked[0].cut.cutoff = 0.25,
        |setup| setup.collision.lamp_masked[0].triangles[0][1][3] = 9.0,
        |setup| setup.collision.model.points.push([1.0; 3]),
        |setup| setup.world[1][2][0] = 5.0,
        |setup| setup.surfaces[0].size[0] = 17,
        |setup| setup.surfaces[0].sides = Sides::Two,
        |setup| setup.origin.y = 1.0,
        |setup| setup.side = 8192,
        |setup| setup.stamp += 1,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut setup = Setup::new();
        change(&mut setup);
        assert_ne!(setup.key(), base, "change {index}");
    }
}
