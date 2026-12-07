use bevy::asset::Handle;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::mesh::Mesh;
use bevy::transform::components::Transform;
use p2_assets::{DecoMaps, Model, TexelMap, read_static_mesh, read_static_mesh_materials, layer_alpha, texture_bgra, texture_heights};
use p2_bevy_assets::{alpha_map_image, modulate_2x, terrain_layer_mesh, unreal_transform};
use p2_bevy_assets::library::Game;
use p2_math::Vector;
use p2_package::PackageId;
use rustc_hash::FxHashMap;
use super::{MaterialCache, PendingAssets, SceneAssets, SectionChunks, sections_of_static_mesh};
use super::static_meshes::grid_cell;
use crate::lighting::actor_light::keep_for_relighting;
use crate::world::level_collision::GREY_ALBEDO;
use crate::world::scene::{MaterialImages, ModelView, SectionView, ZoneCulled, merged_box, points_box};

struct TerrainSurface<'a> {
    terrain: &'a p2_assets::Terrain,
    normals: &'a [[f32; 3]],
    alpha_uvs: &'a [[f32; 2]],
    lighting: Option<&'a [[u8; 4]]>,
}

struct DrawnLayer {
    index: usize,
    image: Handle<Image>,
    uvs: Vec<[f32; 2]>,
    alpha_map: Handle<Image>,
    alpha: Vec<f32>,
    glow: Option<Handle<Image>>,
    shader_layers: crate::world::shader_layers::Layers,
    matrix: [[f32; 4]; 4],
}

struct DecorationLayer {
    mesh: i32,
    placements: Vec<p2_assets::Decoration>,
    in_sky: bool,
    zone: u8,
}

fn terrain_layers(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    id: PackageId,
    surface: &TerrainSurface,
) -> Vec<DrawnLayer> {
    let mut layers = Vec::new();
    for (index, layer) in surface.terrain.layers.iter().enumerate() {
        if layer.texture == 0 || layer.alpha_map == 0 {
            break;
        }
        let map = game.texture(id, layer.alpha_map);
        let Some((width, height, alpha)) = map.and_then(|parsed| layer_alpha(&parsed.texture, parsed.palette.as_deref())) else {
            continue;
        };
        let Some(found) = cache.images(game, t, id, layer.texture) else { continue };
        let shader_layers = found.layers();
        let MaterialImages { image, glow, .. } = found;
        let per_vertex = surface.alpha_uvs.iter().map(|&uv| filtered_alpha_reach(&alpha, (width as usize, height as usize), uv)).collect();
        let alpha_map = t.add_image(alpha_map_image(width, height, &alpha));
        let uvs = surface.terrain.layer_uvs(layer);
        layers.push(DrawnLayer { index, image, uvs, alpha_map, alpha: per_vertex, glow, shader_layers, matrix: layer.matrix });
    }
    layers
}

/// The nearest texel alone misses paint fading in from a neighbour between subdivided vertices.
fn filtered_alpha_reach(alpha: &[u8], (w, h): (usize, usize), [u, v]: [f32; 2]) -> f32 {
    let texels = |at: f32, side: usize| {
        let texel = at * side as f32 - 0.5;
        let index = |t: f32| (t.max(0.0) as usize).min(side - 1);
        index((texel + 1e-3).floor())..=index((texel - 1e-3).ceil())
    };
    let rows = texels(v, h);
    texels(u, w).flat_map(|x| rows.clone().map(move |y| alpha[y * w + x])).max().map_or(0.0, |a| f32::from(a) / 255.0)
}

fn sector_sections(
    t: &mut PendingAssets,
    surface: &TerrainSurface,
    triangles: &[[usize; 3]],
    drawn: &[&DrawnLayer],
    in_sky: bool,
) -> (Vec<SectionView>, Vec<Handle<Mesh>>) {
    let TerrainSurface { terrain, normals, alpha_uvs, lighting } = *surface;
    let shader_layers = drawn.iter().any(|layer| {
        let shader = &layer.shader_layers;
        layer.glow.is_some() || shader.detail.is_some() || shader.specular.is_some() || shader.flat_specular.is_some() || shader.stages.is_some()
    });
    let mut handles = Vec::new();
    let mut section = |t: &mut PendingAssets, mut mesh: Mesh, alpha_mode: AlphaMode, texture: &Handle<Image>| {
        if !in_sky {
            keep_for_relighting(&mut mesh);
        }
        let chunks = if alpha_mode == AlphaMode::Opaque { crate::world::world_pass::chunks_of(&mut mesh) } else { None };
        let mesh = t.add_mesh(mesh);
        handles.push(mesh.clone());
        SectionView {
            mesh,
            texture: Some(texture.clone()),
            alpha_mode,
            no_scene_lights: true,
            fullbright: false,
            glow: None,
            layers: Default::default(),
            lightmap: None,
            two_sided: false,
            uv: Vec::new(),
            skin: None,
            tint: [1.0; 4],
            alpha_map: None,
            terrain: Vec::new(),
            chunks,
            world_pass: crate::world::scene::WorldPassUse::Drawn,
            bsp_node: None,
            source: crate::world::scene::SectionSource::Other,
            terrain_layer: None,
        }
    };
    let sector_vertices = p2_bevy_assets::SectorVertices::new(triangles, terrain.vertices.len());
    let sections: Vec<SectionView> = if crate::world::terrain_material::one_pass(drawn.len(), shader_layers) {
        let mesh = terrain_layer_mesh(&terrain.vertices, normals, &sector_vertices, &[], alpha_uvs, lighting, None);
        let terrain_layers = drawn
            .iter()
            .map(|layer| crate::world::terrain_material::TerrainPassLayer {
                texture: layer.image.clone(),
                alpha_map: layer.alpha_map.clone(),
                matrix: layer.matrix,
            })
            .collect();
        vec![SectionView { terrain: terrain_layers, ..section(t, mesh, AlphaMode::Opaque, &drawn[0].image) }]
    } else {
        let mut first = true;
        drawn
            .iter()
            .map(|layer| {
                let opaque = std::mem::take(&mut first);
                let mesh =
                    terrain_layer_mesh(&terrain.vertices, normals, &sector_vertices, &layer.uvs, alpha_uvs, lighting, Some(layer.alpha.as_slice()));
                SectionView {
                    glow: layer.glow.clone(),
                    layers: layer.shader_layers.clone(),
                    alpha_map: Some(layer.alpha_map.clone()),
                    terrain_layer: (!opaque).then_some(layer.index as u32),
                    ..section(t, mesh, if opaque { AlphaMode::Opaque } else { AlphaMode::Blend }, &layer.image)
                }
            })
            .collect()
    };
    (sections, handles)
}

fn decoration_models(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    id: PackageId,
    layer: DecorationLayer,
    level_default: Option<(PackageId, i32)>,
) -> Option<Vec<ModelView>> {
    let DecorationLayer { mesh: mesh_reference, placements, in_sky, zone } = layer;
    let (mesh_id, mesh_export) = game.export_of(id, mesh_reference)?;
    let (mesh, materials) = {
        let (pkg, file) = game.data(mesh_id);
        let export = &pkg.exports[mesh_export];
        (read_static_mesh(pkg, file, export).ok()?, read_static_mesh_materials(pkg, file, export).unwrap_or_default())
    };
    let sections = sections_of_static_mesh(&mesh, t, SectionChunks::Chunked, |t, i| {
        let (package, material) = match decoration_material(&materials, i) {
            Some(material) => (mesh_id, material),
            None => level_default.unwrap_or((mesh_id, 0)),
        };
        cache.images(game, t, package, material)
    });
    let radius = mesh.positions.iter().map(|&p| Vector::from(p).size_squared()).fold(0.0_f32, f32::max).sqrt();
    let mut by_color: FxHashMap<([u8; 3], [i32; 2]), (Vec<Transform>, [f32; 3], [f32; 3])> = FxHashMap::default();
    for d in &placements {
        let color = [0, 1, 2].map(|i| ((u16::from(d.color[i]) + 4) / 8 * 8).min(255) as u8);
        let (location, scale) = (<[f32; 3]>::from(d.location), <[f32; 3]>::from(d.scale));
        let transform = unreal_transform(location.into(), d.rotation, scale.into(), [0.0; 3].into());
        let reach = radius * scale.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        let (low, high) = (location.map(|c| c - reach), location.map(|c| c + reach));
        let (instances, min, max) = by_color.entry((color, grid_cell(transform.translation))).or_insert((Vec::new(), low, high));
        instances.push(transform);
        (*min, *max) = merged_box((*min, *max), (low, high));
    }
    let models = by_color
        .into_iter()
        .map(|((color, _), (instances, min, max))| {
            let tint = |s: &SectionView| std::array::from_fn(|i| s.tint[i] * color.get(i).copied().map_or(1.0, modulate_2x));
            let sections = sections.iter().map(|s| SectionView { no_scene_lights: true, tint: tint(s), ..s.clone() }).collect();
            let zone = (!in_sky).then(|| ZoneCulled { zones: vec![zone], min, max, only_from: None });
            ModelView { sections, instances, zone, casts: false }
        })
        .collect();
    Some(models)
}

fn decoration_material(materials: &[i32], section: usize) -> Option<i32> {
    materials.get(section).copied().filter(|&material| material != 0)
}

pub struct TerrainZones<'a> {
    pub model: &'a Model,
    pub sky_zone: Option<u8>,
    pub terrain_zones: &'a [bool],
}

pub struct TerrainParts {
    pub models: Vec<ModelView>,
    pub sky_models: Vec<ModelView>,
    pub static_terrains: Vec<p2_assets::Terrain>,
    pub terrain_albedos: Vec<[f32; 3]>,
    pub terrain_sectors: Vec<crate::lighting::terrain_light::TerrainSector>,
    pub terrains: usize,
    pub hidden_terrains: usize,
    pub drawn_decorations: usize,
}

pub fn terrain_models(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    id: PackageId,
    zones: &TerrainZones,
    terrain_infos: Vec<p2_assets::Terrain>,
) -> TerrainParts {
    let (mut models, mut sky_models) = (Vec::new(), Vec::new());
    let mut terrains = 0;
    let mut hidden_terrains = 0;
    let mut static_terrains = Vec::new();
    let mut terrain_albedos = Vec::new();
    let mut decorations = Vec::new();
    let mut terrain_sectors = Vec::new();
    for mut terrain in terrain_infos {
        let heights =
            game.texture(id, terrain.heightmap).and_then(|parsed| texture_heights(&parsed.texture));
        if let Some((width, height, heights)) = heights
            && (width as usize, height as usize) == (terrain.width, terrain.height)
        {
            terrain.vertices = terrain.vertices_from_heights(&heights);
        }
        if terrain.vertices.is_empty() {
            continue;
        }
        terrains += 1;
        let base = terrain.layers.iter().find(|layer| layer.texture != 0).and_then(|layer| cache.images(game, t, id, layer.texture));
        terrain_albedos.push(base.map_or(GREY_ALBEDO, |base| base.albedo));
        let zone = p2_collision::point_zone(zones.model, terrain.location);
        let in_sky = zones.sky_zone == Some(zone);
        if !in_sky && !zones.terrain_zones.get(usize::from(zone)).copied().unwrap_or(true) {
            hidden_terrains += 1;
            static_terrains.push(terrain);
            continue;
        }
        for layer in terrain.deco_layers.iter().filter(|layer| layer.show_on_terrain) {
            let mut map = |reference: i32| (reference != 0).then(|| game.texture(id, reference)).flatten();
            let density = map(layer.density_map).and_then(|parsed| layer_alpha(&parsed.texture, parsed.palette.as_deref()));
            let scale = map(layer.scale_map).and_then(|parsed| texture_bgra(&parsed.texture));
            let color = map(layer.color_map).and_then(|parsed| texture_bgra(&parsed.texture));
            let maps = DecoMaps {
                density: density.as_ref().map(|(w, h, texels)| TexelMap { width: *w as usize, height: *h as usize, texels }),
                scale: scale.as_ref().map(|(w, h, texels)| TexelMap { width: *w as usize, height: *h as usize, texels }),
                color: color.as_ref().map(|(w, h, texels)| TexelMap { width: *w as usize, height: *h as usize, texels }),
            };
            let placements = terrain.decorations(layer, &terrain.vertices, &maps);
            decorations.push(DecorationLayer { mesh: layer.static_mesh, placements, in_sky, zone });
        }
        let detail = p2_bevy_assets::terrain_detail();
        let drawn = terrain.subdivided(detail);
        let normals = drawn.vertex_normals();
        let alpha_uv = |at: usize, side: usize| (at as f32 / detail as f32 + 0.5) / side as f32;
        let alpha_uvs: Vec<[f32; 2]> =
            (0..drawn.vertices.len()).map(|i| [alpha_uv(i % drawn.width, terrain.width), alpha_uv(i / drawn.width, terrain.height)]).collect();
        let surface = TerrainSurface {
            terrain: &drawn,
            normals: &normals,
            alpha_uvs: &alpha_uvs,
            lighting: (!drawn.vertex_colors.is_empty()).then_some(drawn.vertex_colors.as_slice()),
        };
        let layers = terrain_layers(game, t, cache, id, &surface);
        let sector = terrain.sector_size.max(1);
        let quads = |side: usize| (side / sector * sector).saturating_sub(1) * detail;
        let (quads_x, quads_y, size) = (quads(terrain.width), quads(terrain.height), sector * detail);
        for y0 in (0..quads_y).step_by(size) {
            for x0 in (0..quads_x).step_by(size) {
                let terrain = &drawn;
                let triangles: Vec<[usize; 3]> = (y0..(y0 + size).min(quads_y))
                    .flat_map(|y| (x0..(x0 + size).min(quads_x)).flat_map(move |x| terrain.quad_triangles(x, y)))
                    .collect();
                let Some((min, max)) = points_box(triangles.iter().flatten().map(|&i| terrain.vertices[i])) else { continue };
                let drawn: Vec<&DrawnLayer> = layers.iter().filter(|layer| triangles.iter().flatten().any(|&i| layer.alpha[i] > 0.0)).collect();
                let (sections, handles) = sector_sections(t, &surface, &triangles, &drawn, in_sky);
                if !in_sky && !handles.is_empty() {
                    let order = p2_bevy_assets::terrain_sector_vertices(&triangles, terrain.vertices.len());
                    terrain_sectors.push(crate::lighting::terrain_light::TerrainSector {
                        meshes: handles,
                        positions: order.iter().map(|&i| terrain.vertices[i]).collect(),
                        normals: order.iter().map(|&i| normals[i]).collect(),
                        baked: order.iter().map(|&i| p2_bevy_assets::terrain_vertex_color(surface.lighting, i)).collect(),
                        min: min.into(),
                        max: max.into(),
                    });
                }
                let zone = (!in_sky).then(|| ZoneCulled { zones: vec![zone], min, max, only_from: None });
                let drawn_by = if in_sky { &mut sky_models } else { &mut models };
                drawn_by.push(ModelView { sections, instances: vec![Transform::IDENTITY], zone, casts: !in_sky });
            }
        }
        static_terrains.push(terrain);
    }
    let mut drawn_decorations = 0;
    let level_default = game.level_default_texture(id);
    for layer in decorations.into_iter().filter(|layer| !layer.placements.is_empty()) {
        let (count, in_sky) = (layer.placements.len(), layer.in_sky);
        let Some(decorated) = decoration_models(game, t, cache, id, layer, level_default) else { continue };
        drawn_decorations += count;
        let drawn_by = if in_sky { &mut sky_models } else { &mut models };
        drawn_by.extend(decorated);
    }
    TerrainParts { models, sky_models, static_terrains, terrain_albedos, terrain_sectors, terrains, hidden_terrains, drawn_decorations }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_or_missing_decoration_material_has_none() {
        let materials = [7, 0];
        assert_eq!(decoration_material(&materials, 0), Some(7));
        assert_eq!(decoration_material(&materials, 1), None);
        assert_eq!(decoration_material(&materials, 2), None);
    }

    #[test]
    fn a_vertex_between_texel_centres_reaches_both_texels() {
        let alpha = [0, 255, 0, 0];
        let at = |texel: f32| [(texel + 0.5) / 4.0, 0.5];
        assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(0.0)), 0.0);
        assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(1.0 / 3.0)), 1.0);
        assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0 - 1.0 / 3.0)), 1.0);
        assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0)), 0.0);
        assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(3.0)), 0.0);
    }
}
