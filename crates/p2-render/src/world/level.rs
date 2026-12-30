use p2_assets::{Model, Terrain};
use p2_collision::{MeshCollision, MeshSet};
use rustc_hash::FxHashMap;

use crate::world::level_collision::{MaskedCaster, StaticCollision};
use crate::world::scene::Scene;

mod assets;
mod bsp;
mod materials;
mod mesh_sections;
mod static_meshes;
mod switches;
mod terrain;
mod vertex_mesh;

pub use assets::{ActorTexture, PendingAssets, SceneAssets};
pub use bsp::{BspParts, bsp_groups, bsp_models};
pub use materials::{CombinedSkin, MaterialCache, ProjectorImage, SkinMaterial, SwitchImage, TintedSkin, mark_restyled, projector_image, switched_images};
pub use mesh_sections::{SectionChunks, Skinning, sections_of_static_mesh, skeletal_draw_meshes, skeletal_mesh_sections, skeletal_sections, vertex_model};
pub use vertex_mesh::{FrameMix, VertexModel, VertexPart, VertexSequence, frame_points, point_normals};
pub use switches::{MaterialSwitches, switch_materials};
pub use static_meshes::{MeshPlacing, PlacedSkin, Placement, StaticLevel, StaticParts, antiportal_actors, resolve_mesh_paths, static_models};
pub use terrain::{TerrainParts, TerrainZones, terrain_models};

pub fn static_collision(
    (model, bsp_opaque): (Model, FxHashMap<(i32, bool), bool>),
    terrains: Vec<Terrain>,
    meshes: Vec<std::sync::Arc<MeshCollision>>,
    solid_meshes: Vec<MeshCollision>,
    lamp_casters: Vec<[[f32; 3]; 3]>,
    lamp_masked: Vec<MaskedCaster>,
    fixtures: Vec<[[f32; 3]; 2]>,
) -> StaticCollision {
    StaticCollision {
        model,
        bsp_opaque,
        terrains,
        mesh_set: MeshSet::new(&meshes),
        meshes,
        solid_set: MeshSet::new(&solid_meshes),
        solid_meshes,
        lamp_casters,
        lamp_masked,
        fixtures,
    }
}

pub fn bake_lamps(scene: &mut Scene) -> Option<crate::lighting::lamps::LoadBake> {
    let (Some(collision), Some(environment)) = (&scene.collision, &scene.lighting) else { return None };
    let (bakes, how) = crate::lighting::lamps::bake_for_load(environment, collision, &scene.shadow_surfaces, -scene.center, scene.sky.as_ref().map(|sky| sky.zone))?;
    scene.light_bakes = Some(bakes);
    Some(how)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/level.rs"]
mod tests;
