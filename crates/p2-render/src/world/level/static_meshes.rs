use std::collections::BTreeMap;
use std::sync::Arc;
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::mesh::Mesh;
use bevy::transform::components::Transform;
use p2_assets::{Model, StaticMesh, read_convex_volume, read_static_mesh, read_static_mesh_instance, read_static_mesh_materials};
use p2_bevy_assets::{MeshBatch, lighting_colors, mirrors, static_mesh_to_meshes, to_bevy};
use p2_bevy_assets::library::{Game, export_reference};
use p2_collision::MeshCollision;
use p2_math::{Rotator, Vector};
use p2_package::{Package, PackageId};
use p2_render_cpu::{AntiportalActor, MeshPlacement, instance_fits};
use super::{MaterialCache, PendingAssets, SceneAssets, SkinMaterial};
use super::mesh_sections::static_section;
use crate::lighting::actor_light::{ActorLit, LightEnvironment, MeshLighting, keep_for_relighting};
use crate::world::components::{FollowActor, StaticMeshLod};
use crate::world::level_collision::{MaskedCaster, masked_triangles};
use crate::world::scene::{MaterialImages, ModelView, MovingModel, SectionView, ZoneCulled, merged_box, points_box};

const CELL: f32 = 2048.0;

pub(super) fn grid_cell(position: Vec3) -> [i32; 2] {
    [(position.x / CELL).floor() as i32, (position.z / CELL).floor() as i32]
}

#[derive(Clone, Copy)]
pub struct Placement {
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
}

pub struct MeshPlacing<I> {
    pub transform: Transform,
    pub instance: Option<(I, MeshLighting)>,
    pub placement: Option<Placement>,
    pub floor: Option<Placement>,
    pub follow: Option<FollowActor>,
    pub fixed: Option<Placement>,
    pub only_from: Option<Vec<u8>>,
    pub lod: Option<StaticMeshLod>,
    pub shadow_cast: bool,
}

pub(super) fn placed_box(local: Option<([f32; 3], [f32; 3])>, transform: &Transform) -> Option<([f32; 3], [f32; 3])> {
    let (min, max) = local?;
    let affine = transform.compute_affine();
    let corners = (0..8).map(|i: usize| {
        let pick = |axis: usize| if i >> axis & 1 == 0 { min[axis] } else { max[axis] };
        to_bevy(affine.transform_point3(Vec3::new(pick(0), pick(1), pick(2))).to_array())
    });
    points_box(corners)
}

pub struct StaticLevel<'a> {
    pub pkg: &'a Package,
    pub file: &'a [u8],
    pub model: &'a Model,
    pub environment: &'a LightEnvironment,
    pub sky_zone: Option<u8>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct BatchKey {
    material: String,
    uv_sets: [bool; 2],
    has_colors: bool,
    zones: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct StaticParts {
    pub models: Vec<ModelView>,
    pub sky_models: Vec<ModelView>,
    pub followers: Vec<MovingModel<FollowActor>>,
    pub collisions: Vec<Arc<MeshCollision>>,
    pub floors: Vec<Arc<MeshCollision>>,
    pub solid_meshes: Vec<MeshCollision>,
    pub lamp_casters: Vec<[[f32; 3]; 3]>,
    pub lamp_masked: Vec<MaskedCaster>,
    pub fixtures: Vec<[[f32; 3]; 2]>,
    batches: BTreeMap<BatchKey, (SectionView, MeshBatch, ([f32; 3], [f32; 3]))>,
    pub lit_actors: usize,
}

impl StaticParts {
    fn cast_masked_section(&mut self, section: &Mesh, view: &SectionView, transform: &Transform) {
        let (AlphaMode::Mask(cutoff @ ..=1.0), Some(image)) = (view.alpha_mode, &view.texture) else { return };
        let index = self.lamp_masked.iter().position(|caster| caster.image.id() == image.id() && caster.cutoff == cutoff).unwrap_or_else(|| {
            self.lamp_masked.push(MaskedCaster { image: image.clone(), cutoff, triangles: Vec::new() });
            self.lamp_masked.len() - 1
        });
        self.lamp_masked[index].triangles.extend(masked_triangles(section, transform));
    }

    fn batch(&mut self, (section, view, material): (&Mesh, &SectionView, &str), transform: &Transform, colors: Option<&[[f32; 4]]>, culled: Option<&ZoneCulled>) {
        let reach = culled.map_or(([0.0; 3], [0.0; 3]), |zone| (zone.min, zone.max));
        let key = BatchKey {
            material: material.to_owned(),
            uv_sets: [Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1].map(|set| section.attribute(set).is_some()),
            has_colors: colors.is_some(),
            zones: culled.map(|zone| zone.zones.clone()),
        };
        let (_, batch, held) = self.batches.entry(key).or_insert_with(|| (view.clone(), MeshBatch::default(), reach));
        batch.push(section, transform, colors);
        *held = merged_box(*held, reach);
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlacedSkin {
    /// Reference 0 draws the mesh's own material.
    Packaged((PackageId, i32)),
    Made(SkinMaterial),
}

fn section_images(game: &mut Game, t: &mut PendingAssets, cache: &MaterialCache, skin: Option<&PlacedSkin>, (mesh_id, material): (PackageId, Option<i32>)) -> Option<MaterialImages> {
    let override_images = match skin {
        Some(&PlacedSkin::Packaged((package, skin))) if skin != 0 => cache.images(game, t, package, skin),
        Some(PlacedSkin::Made(skin)) => cache.skin_images(game, t, skin),
        Some(PlacedSkin::Packaged(_)) | None => None,
    };
    override_images.or_else(|| cache.images(game, t, mesh_id, material?))
}

fn placed_section(base: &Mesh, view: &SectionView, mesh: &StaticMesh, lighting: Option<&[[u8; 4]]>) -> (Mesh, SectionView) {
    let (mut section, mut view) = (base.clone(), view.clone());
    match lighting.filter(|_| !view.fullbright) {
        Some(lighting) => section.insert_attribute(Mesh::ATTRIBUTE_COLOR, view.layers.vertex_colors(&lighting_colors(lighting), mesh).into_owned()),
        // The lit mesh shader would take the base's white vertex colours for its light.
        None => view.fullbright |= section.contains_attribute(Mesh::ATTRIBUTE_COLOR),
    }
    (section, view)
}

#[expect(clippy::too_many_lines, reason = "one mesh's sections, its lamp casters and every way a placing of it is drawn")]
fn static_mesh_models(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    level: &StaticLevel,
    ((mesh_package, reference), skins): ((PackageId, i32), Vec<PlacedSkin>),
    placements: Vec<MeshPlacing<Option<i32>>>,
    parts: &mut StaticParts,
) -> bool {
    let mesh = game.export_of(mesh_package, reference).and_then(|(mesh_id, mesh_export)| {
        let (pkg, file) = game.data(mesh_id);
        let export = &pkg.exports[mesh_export];
        let mesh = read_static_mesh(pkg, file, export).ok()?;
        Some((mesh_id, mesh, read_static_mesh_materials(pkg, file, export).unwrap_or_default()))
    });
    let Some((mesh_id, mesh, materials)) = mesh else { return false };
    let sphere = crate::lighting::actor_light::mesh_sphere(&mesh);
    let mut base = static_mesh_to_meshes(&mesh);
    let views: Vec<_> = base.iter_mut().enumerate().map(|(i, section)| {
        let found = section_images(game, t, cache, skins.get(i), (mesh_id, materials.get(i).copied()));
        SectionView { no_scene_lights: true, ..static_section(section, &mesh, found) }
    }).collect();
    let unbatched: Vec<bool> = base.iter().zip(&views).map(|(section, view)| !matches!(view.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)) || section.contains_attribute(Mesh::ATTRIBUTE_COLOR)).collect();
    let material_keys: Vec<String> = views.iter().map(SectionView::material_key).collect();
    let sections = |t: &mut PendingAssets, lighting: Option<&[[u8; 4]]>, relit: bool, mirrored: bool, keep: &dyn Fn(usize) -> bool| -> Vec<SectionView> {
        base.iter()
            .zip(&views)
            .enumerate()
            .filter(|&(i, _)| keep(i))
            .map(|(_, (section, view))| {
                let (mut section, view) = placed_section(section, view, &mesh, lighting);
                if relit {
                    keep_for_relighting(&mut section);
                }
                if mirrored {
                    section.invert_winding().ok();
                }
                SectionView { mesh: t.add_mesh(section), ..view }
            })
            .collect()
    };
    let local_box = points_box(mesh.positions.iter().map(|&p| to_bevy(p)));
    let mut unlit: [Vec<(Transform, Option<ZoneCulled>)>; 2] = Default::default();
    let mut shared: Option<Arc<StaticMesh>> = None;
    for MeshPlacing { transform, instance, placement, floor, follow, fixed, only_from, lod, shadow_cast } in placements {
        let collision = placement.map(|Placement { location, rotation, scale, pre_pivot }| Arc::new(MeshCollision::new(&mesh, location, rotation, scale, pre_pivot)));
        if let Some(Placement { location, rotation, scale, pre_pivot }) = floor {
            parts.floors.push(collision.clone().unwrap_or_else(|| Arc::new(MeshCollision::new(&mesh, location, rotation, scale, pre_pivot))));
        }
        let world_box = placed_box(local_box, &transform);
        let zones = world_box.map_or_else(Vec::new, |(min, max)| p2_collision::box_zones(level.model, min.into(), max.into()));
        let (in_sky, in_world) = crate::world::scene::sky_and_world(&zones, level.sky_zone);
        if let Some(Placement { location, rotation, scale, pre_pivot }) = fixed.filter(|_| in_world) {
            let built;
            let placed: &MeshCollision = if let Some(collision) = &collision {
                collision
            } else {
                built = MeshCollision::new(&mesh, location, rotation, scale, pre_pivot);
                &built
            };
            for (section, view) in base.iter().zip(&views).filter(|_| shadow_cast) {
                parts.cast_masked_section(section, view, &transform);
            }
            parts.fixtures.extend(crate::lighting::lamp_size::fixture_box(placed.triangles()));
            let mut solid = Vec::new();
            for (index, triangle) in placed.triangles().iter().enumerate() {
                let opaque = |slot: &usize| views.get(*slot).is_some_and(|view| view.alpha_mode == AlphaMode::Opaque);
                if placed.slot(index).map(|slot| slot as usize).filter(opaque).is_none() {
                    continue;
                }
                if shadow_cast {
                    parts.lamp_casters.push(*triangle);
                }
                if collision.is_none() {
                    solid.push(*triangle);
                }
            }
            if !solid.is_empty() {
                parts.solid_meshes.push(MeshCollision::placed(solid, Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO));
            }
        }
        parts.collisions.extend(collision);
        let mirrored = mirrors(&transform);
        let lit = instance.map(|(reference, lighting)| {
            let export = reference.and_then(|reference| level.pkg.exports.get(usize::try_from(reference - 1).ok()?));
            let instance = export.and_then(|export| read_static_mesh_instance(level.pkg, level.file, export).ok());
            let fits = instance.as_ref().is_some_and(|instance| instance_fits(&mesh, instance));
            (level.environment.mesh_colors(level.model, &mesh, sphere, instance.as_ref(), &lighting, 0.0), fits, lighting)
        });
        let (lighting, relit): (Option<_>, Option<_>) = lit.map(|(colors, fits, lighting)| (colors, (fits, lighting))).unzip();
        if fixed.is_some() && in_sky && (follow.is_none() || !in_world) {
            parts.sky_models.push(ModelView { sections: sections(t, lighting.as_deref(), false, mirrored, &|_| true), instances: vec![transform], zone: None, casts: false });
            if !in_world {
                continue;
            }
        }
        if let Some(follow) = follow {
            let relight = relit.filter(|&(fits, _)| !fits).map(|(_, lighting)| {
                let mesh = shared.get_or_insert_with(|| Arc::new(mesh.clone())).clone();
                ActorLit::static_mesh(follow.actor, mesh, lighting.placement.scale, lighting.placement.pre_pivot)
                    .baked_at(lighting.placement.location, lighting.placement.rotation, lighting.glow)
            });
            parts.followers.push(MovingModel { sections: sections(t, lighting.as_deref(), relight.is_some(), mirrored, &|_| true), transform, follow, lit: relight, lod, fixed: fixed.is_some() });
            continue;
        }
        parts.lit_actors += usize::from(lighting.is_some());
        let zone = world_box.filter(|_| !level.model.leaves.is_empty()).map(|(min, max)| ZoneCulled { zones, min, max, only_from: only_from.clone() });
        if only_from.is_some() {
            parts.models.push(ModelView { sections: sections(t, lighting.as_deref(), false, mirrored, &|_| true), instances: vec![transform], zone, casts: true });
            continue;
        }
        let colors = lighting.as_deref().map(lighting_colors);
        let culled = zone.as_ref().filter(|zone| !zone.zones.is_empty());
        for (i, section) in base.iter().enumerate().filter(|&(i, _)| !unbatched[i]) {
            let view = &views[i];
            let colors = colors.as_deref().filter(|_| !view.fullbright).map(|colors| view.layers.vertex_colors(colors, &mesh));
            parts.batch((section, view, &material_keys[i]), &transform, colors.as_deref(), culled);
        }
        if unbatched.contains(&true) {
            match lighting {
                Some(lighting) => parts.models.push(ModelView { sections: sections(t, Some(&lighting), false, mirrored, &|i| unbatched[i]), instances: vec![transform], zone, casts: true }),
                None => unlit[usize::from(mirrored)].push((transform, zone)),
            }
        }
    }
    for (mirrored, unlit) in unlit.into_iter().enumerate().filter(|(_, unlit)| !unlit.is_empty()) {
        let sections = sections(t, None, false, mirrored == 1, &|i| unbatched[i]);
        parts.models.extend(unlit.into_iter().map(|(transform, zone)| ModelView { sections: sections.clone(), instances: vec![transform], zone, casts: true }));
    }
    true
}


pub fn resolve_mesh_paths(
    game: &mut Game,
    id: PackageId,
    mesh_paths: BTreeMap<(String, Vec<Option<SkinMaterial>>), Vec<MeshPlacing<Option<String>>>>,
    placements: &mut BTreeMap<((PackageId, i32), Vec<PlacedSkin>), Vec<MeshPlacing<Option<i32>>>>,
) -> usize {
    let mut missing = 0;
    for ((mesh, skins), actors) in mesh_paths {
        let mesh = game.export_by_path_of_class(&mesh, "StaticMesh").map(|(package, e)| (package, export_reference(e)));
        let mut export = |path: &str| game.export_by_path(path).map(|(package, e)| (package, export_reference(e)));
        let Some(mesh) = mesh else {
            missing += 1;
            continue;
        };
        let skins = skins
            .into_iter()
            .map(|skin| match skin {
                Some(SkinMaterial::Path(path)) => PlacedSkin::Packaged(export(&path).unwrap_or((id, 0))),
                Some(made) => PlacedSkin::Made(made),
                None => PlacedSkin::Packaged((id, 0)),
            })
            .collect();
        let actors = actors
            .into_iter()
            .map(|MeshPlacing { transform, instance, placement, floor, follow, fixed, only_from, lod, shadow_cast }| {
                let instance = instance.map(|(path, lighting)| {
                    let reference = path.and_then(|path| export(&path)).filter(|&(p, _)| p == id).map(|(_, reference)| reference);
                    (reference, lighting)
                });
                MeshPlacing { transform, instance, placement, floor, follow, fixed, only_from, lod, shadow_cast }
            })
            .collect::<Vec<_>>();
        placements.entry((mesh, skins)).or_default().extend(actors);
    }
    missing
}


pub fn antiportal_actors(game: &mut Game, model: &Model, paths: &[(String, MeshPlacement)]) -> Vec<AntiportalActor> {
    paths
        .iter()
        .filter_map(|(path, placement)| {
            let (package, export) = game.export_by_path_of_class(path, "ConvexVolume")?;
            let (pkg, file) = game.data(package);
            let volume = read_convex_volume(pkg, file, &pkg.exports[export]).ok()?;
            AntiportalActor::new(&volume, placement, |min, max| p2_collision::box_zones(model, min, max))
        })
        .collect()
}

pub fn static_models(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    level: &StaticLevel,
    placements: BTreeMap<((PackageId, i32), Vec<PlacedSkin>), Vec<MeshPlacing<Option<i32>>>>,
) -> (StaticParts, usize, usize) {
    let (mut parts, mut missing) = (StaticParts::default(), 0);
    for (mesh, placements) in placements {
        if !static_mesh_models(game, t, cache, level, mesh, placements, &mut parts) {
            missing += 1;
        }
    }
    let batches = std::mem::take(&mut parts.batches);
    let merged = batches.len();
    for (key, (view, batch, (min, max))) in batches.into_iter().filter(|(_, (_, batch, _))| !batch.is_empty()) {
        let mut mesh = batch.into_mesh();
        let chunks = crate::world::world_pass::chunks_of(&mut mesh);
        let zone = key.zones.map(|zones| ZoneCulled { zones, min, max, only_from: None });
        parts.models.push(ModelView { sections: vec![SectionView { mesh: t.add_mesh(mesh), chunks, ..view }], instances: vec![Transform::IDENTITY], zone, casts: true });
    }
    (parts, missing, merged)
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/static_meshes.rs"]
mod tests;
