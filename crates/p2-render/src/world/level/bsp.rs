use std::collections::BTreeMap;
use std::sync::Arc;
use bevy::asset::Handle;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{UVec2, Vec3};
use bevy::mesh::Mesh;
use bevy::transform::components::Transform;
use p2_assets::{Model, ModelPolygon, poly_flags};
use p2_bevy_assets::{TextureDecode, model_polygons_to_mesh, texture_image, to_bevy};
use p2_bevy_assets::library::Game;
use p2_package::PackageId;
use rustc_hash::FxHashMap;
use super::{MaterialCache, PendingAssets, SceneAssets};
use super::static_meshes::grid_cell;
use crate::lighting::lamps::grid::{ShadowSurface, chart_polygons};
use crate::world::level_collision::{MaskedCaster, NO_BSP_SHADOW, masked_triangles};
use crate::world::scene::{MaterialImages, ModelView, SectionSource, SectionView, ZoneCulled, points_box};

const TWO_SIDED_DRAW: u32 = poly_flags::TWO_SIDED | poly_flags::PORTAL;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct BspKey {
    pub(crate) in_sky: bool,
    material: i32,
    atlas: Option<usize>,
    flags: u32,
    pub(crate) zones: Option<Vec<u8>>,
    cell: [i32; 2],
}

pub fn bsp_groups<'a>(
    model: &Model,
    polygons: &'a [ModelPolygon],
    sky_zone: Option<u8>,
) -> BTreeMap<BspKey, Vec<(&'a ModelPolygon, Option<Vec<[f32; 2]>>)>> {
    let backdrop = if sky_zone.is_some() { poly_flags::FAKE_BACKDROP } else { 0 };
    let hidden = poly_flags::INVISIBLE | backdrop;
    let drawing = poly_flags::TRANSLUCENT | TWO_SIDED_DRAW | poly_flags::UNLIT | NO_BSP_SHADOW;
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for polygon in polygons.iter().filter(|p| p.poly_flags & hidden == 0) {
        let node = model.nodes.get(polygon.node);
        let in_sky = sky_zone.is_some_and(|zone| node.is_some_and(|node| node.zones[1] == zone));
        let translucent = polygon.poly_flags & poly_flags::TRANSLUCENT != 0;
        let zones = node.filter(|_| !in_sky).map(|node| {
            let mut zones = if polygon.poly_flags & TWO_SIDED_DRAW == 0 { vec![node.zones[1]] } else { node.zones.to_vec() };
            zones.sort_unstable();
            zones.dedup();
            zones
        });
        let zones = zones.filter(|zones| translucent || !zones.contains(&0));
        let at = if translucent && zones.is_some() { polygon.positions.first().map_or([0, 0], |&p| grid_cell(Vec3::from(to_bevy(p)))) } else { [0, 0] };
        let (atlas, uvs) = model.light_map_uvs(polygon).unzip();
        groups.entry(BspKey { in_sky, material: polygon.material, atlas, flags: polygon.poly_flags & drawing, zones, cell: at }).or_default().push((polygon, uvs));
    }
    groups
}

pub struct BspParts {
    pub models: Vec<ModelView>,
    pub sky_models: Vec<ModelView>,
    pub textured: usize,
    pub lit: usize,
    pub min: Vec3,
    pub max: Vec3,
    pub atlases: Vec<Option<Handle<Image>>>,
    pub bsp_opaque: FxHashMap<(i32, bool), bool>,
    pub masked_casters: Vec<MaskedCaster>,
    pub shadow_surfaces: Arc<[ShadowSurface]>,
}

pub fn bsp_models(
    game: &mut Game,
    t: &mut PendingAssets,
    cache: &MaterialCache,
    id: PackageId,
    model: &Model,
    groups: &BTreeMap<BspKey, Vec<(&ModelPolygon, Option<Vec<[f32; 2]>>)>>,
) -> BspParts {
    let atlases: Vec<Option<Handle<Image>>> = model
        .light_map_textures
        .iter()
        .map(|atlas| {
            if atlas.has_texels() {
                atlas.texture().and_then(|texture| texture_image(&texture, None, TextureDecode::Keep)).map(|image| t.add_image(image))
            } else {
                Some(t.reserve_image())
            }
        })
        .collect();
    let points =
        groups.values().flatten().flat_map(|(p, _)| &p.positions).map(|&p| Vec3::from(to_bevy(p)));
    let (min, max) = points.fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let charted: Vec<&ModelPolygon> = groups.iter().filter(|(key, _)| !key.in_sky).flat_map(|(_, polygons)| polygons.iter().map(|(p, _)| *p)).collect();
    let (surfaces, chart_ids) = chart_polygons(&charted);
    let mut chart_ids = chart_ids.into_iter();
    // Alpha: 0 off the charts, 1 on a chart, 2 + its light map's number on a chart with one.
    let grid_color = |&(chart, light_map): &(Option<u32>, Option<usize>), point: [f32; 3]| match chart.and_then(|id| surfaces.get(id as usize).map(|surface| (id, surface))) {
        Some((id, surface)) => {
            let [u, v] = surface.texel(point);
            [id as f32, u, v, light_map.map_or(1.0, |map| (map + 2) as f32)]
        }
        None => [0.0; 4],
    };
    let (mut textured, mut lit) = (0, 0);
    let (mut models, mut sky_models) = (Vec::new(), Vec::new());
    let mut bsp_opaque = FxHashMap::default();
    let mut masked_casters = Vec::new();
    let mut sizes: FxHashMap<i32, UVec2> = FxHashMap::default();
    for (BspKey { in_sky, material, atlas, flags, zones, .. }, polygons) in groups {
        let (in_sky, material, atlas, flags) = (*in_sky, *material, *atlas, *flags);
        let mut found = cache.images(game, t, id, material);
        if let Some(MaterialImages { state, .. }) = &mut found {
            state.two_sided |= flags & TWO_SIDED_DRAW != 0;
        }
        textured += polygons.len() * usize::from(found.is_some());
        let unlit = flags & poly_flags::UNLIT != 0;
        let lightmap = atlas.and_then(|atlas| atlases.get(atlas).cloned().flatten()).filter(|_| !unlit);
        let reads_grid = !in_sky && lightmap.is_some() && !found.as_ref().is_some_and(MaterialImages::fixed_unlit);
        lit += polygons.len() * usize::from(lightmap.is_some());
        let size = *sizes.entry(material).or_insert_with(|| {
            game.material_size(id, material).map(UVec2::from_array).or_else(|| t.image_size(&found.as_ref()?.image)).unwrap_or(UVec2::splat(128))
        });
        let scale = [1.0 / size.x.max(1) as f32, 1.0 / size.y.max(1) as f32];
        let view = SectionView::textured(Handle::default(), found);
        if view.texture.is_some() {
            bsp_opaque.insert((material, in_sky), view.alpha_mode == AlphaMode::Opaque && (in_sky || view.switch_base().is_none()));
        }
        let mut masked = view.caster_cut().filter(|_| !in_sky && flags & NO_BSP_SHADOW == 0)
            .map(|cut| MaskedCaster { cut, triangles: Vec::new() });
        let sorted = !matches!(view.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
        let fullbright = view.fullbright || unlit;
        let source = if in_sky { SectionSource::Other } else { SectionSource::LevelBsp };
        let mut parts: BTreeMap<Option<usize>, Vec<_>> = BTreeMap::new();
        for polygon in polygons {
            let chart = if in_sky { None } else { chart_ids.next().flatten() };
            parts.entry(sorted.then_some(polygon.0.node)).or_default().push((polygon, chart));
        }
        for (bsp_node, polygons) in parts {
            let light_map = |polygon: &ModelPolygon| model.nodes.get(polygon.node).and_then(|node| node.light_map);
            let mut mesh = model_polygons_to_mesh(polygons.iter().map(|((p, uvs), chart)| (*p, uvs.as_deref(), (*chart, uvs.as_ref().and(light_map(p))))), scale, grid_color);
            if !reads_grid {
                mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR);
            }
            if let Some(caster) = &mut masked {
                caster.triangles.extend(masked_triangles(&mesh, &Transform::IDENTITY));
            }
            let zone = zones.clone().zip(points_box(polygons.iter().flat_map(|((p, _), _)| p.positions.iter().copied())));
            let zone = zone.map(|(zones, (min, max))| ZoneCulled { zones, min, max, only_from: None });
            let chunks = if flags & poly_flags::TRANSLUCENT == 0 { crate::world::world_pass::chunks_of(&mut mesh) } else { None };
            let section = SectionView { mesh: t.add_mesh(mesh), no_scene_lights: true, fullbright, source, lightmap: lightmap.clone().filter(|_| !fullbright), chunks, bsp_node, ..view.clone() };
            let drawn_by = if in_sky { &mut sky_models } else { &mut models };
            drawn_by.push(ModelView { sections: vec![section], instances: vec![Transform::IDENTITY], zone, casts: !in_sky });
        }
        masked_casters.extend(masked);
    }
    BspParts { models, sky_models, textured, lit, min, max, atlases, bsp_opaque, masked_casters, shadow_surfaces: surfaces.into() }
}
