use std::collections::hash_map::Entry;

use bevy::math::Vec3;
use p2_assets::{ModelPolygon, poly_flags};
use p2_bevy_assets::to_bevy;
use rustc_hash::FxHashMap;

pub(crate) const LAMP_TEXEL: f32 = 16.0;
pub(crate) const PATCH_TEXELS: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sides {
    One,
    Two,
}

#[derive(Clone, Debug)]
pub struct ShadowSurface {
    pub origin: [f32; 3],
    pub u: [f32; 3],
    pub v: [f32; 3],
    pub normal: [f32; 3],
    pub size: [u32; 2],
    pub sides: Sides,
}

impl ShadowSurface {
    pub(crate) fn texel(&self, point: [f32; 3]) -> [f32; 2] {
        let offset = Vec3::from(point) - Vec3::from(self.origin);
        [offset.dot(Vec3::from(self.u)) / LAMP_TEXEL, offset.dot(Vec3::from(self.v)) / LAMP_TEXEL]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PatchBox {
    pub(crate) low: [f32; 3],
    pub(crate) high: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) sides: Sides,
}

pub(super) fn cut(surfaces: &[ShadowSurface]) -> (Vec<[u32; 3]>, Vec<(u32, [u32; 2])>) {
    let (mut firsts, mut patches) = (Vec::with_capacity(surfaces.len()), Vec::new());
    for (index, surface) in surfaces.iter().enumerate() {
        let [across, down] = surface.size.map(|side| side.div_ceil(PATCH_TEXELS));
        firsts.push([patches.len() as u32, across, u32::from(surface.sides == Sides::Two)]);
        for pv in 0..down {
            patches.extend((0..across).map(|pu| (index as u32, [pu * PATCH_TEXELS, pv * PATCH_TEXELS])));
        }
    }
    (firsts, patches)
}

pub(super) fn grid_point(surface: &ShadowSurface, [u, v]: [f32; 2]) -> Vec3 {
    Vec3::from(surface.origin) + (Vec3::from(surface.u) * u + Vec3::from(surface.v) * v) * LAMP_TEXEL
}

pub(super) fn patch_box(surface: &ShadowSurface, corner: [u32; 2]) -> PatchBox {
    let end = [0, 1].map(|axis| (corner[axis] + PATCH_TEXELS).min(surface.size[axis]) as f32);
    let [u, v] = corner.map(|at| at as f32);
    let points = [[u, v], [end[0], v], [u, end[1]], end].map(|at| grid_point(surface, at));
    let low = points.iter().fold(Vec3::MAX, |low, &point| low.min(point)) - LAMP_TEXEL;
    let high = points.iter().fold(Vec3::MIN, |high, &point| high.max(point)) + LAMP_TEXEL;
    PatchBox { low: low.to_array(), high: high.to_array(), normal: surface.normal, sides: surface.sides }
}

struct Chart {
    normal: Vec3,
    u: Vec3,
    v: Vec3,
    depth: f32,
    low: [f32; 2],
    high: [f32; 2],
    sides: Sides,
}

pub(crate) fn chart_polygons(polygons: &[&ModelPolygon]) -> (Vec<ShadowSurface>, Vec<Option<u32>>) {
    let mut charts: Vec<Chart> = Vec::new();
    let mut by_surface: FxHashMap<usize, u32> = FxHashMap::default();
    let ids = polygons
        .iter()
        .map(|polygon| {
            if polygon.poly_flags & poly_flags::UNLIT != 0 {
                return None;
            }
            let id = match by_surface.entry(polygon.surface) {
                Entry::Occupied(known) => *known.get(),
                Entry::Vacant(slot) => {
                    let normal = Vec3::from(to_bevy(polygon.normal)).try_normalize()?;
                    let (u, v) = normal.any_orthonormal_pair();
                    let depth = Vec3::from(to_bevy(*polygon.positions.first()?)).dot(normal);
                    charts.push(Chart { normal, u, v, depth, low: [f32::MAX; 2], high: [f32::MIN; 2], sides: Sides::One });
                    *slot.insert((charts.len() - 1) as u32)
                }
            };
            let chart = &mut charts[id as usize];
            if polygon.poly_flags & poly_flags::TWO_SIDED != 0 {
                chart.sides = Sides::Two;
            }
            for &position in &polygon.positions {
                let point = Vec3::from(to_bevy(position));
                for (axis, along) in [chart.u, chart.v].into_iter().enumerate() {
                    chart.low[axis] = chart.low[axis].min(point.dot(along));
                    chart.high[axis] = chart.high[axis].max(point.dot(along));
                }
            }
            Some(id)
        })
        .collect();
    let surfaces = charts
        .into_iter()
        .map(|chart| {
            let extent = [0, 1].map(|axis| chart.high[axis] - chart.low[axis]);
            ShadowSurface {
                origin: (chart.normal * chart.depth + chart.u * chart.low[0] + chart.v * chart.low[1]).to_array(),
                u: chart.u.to_array(),
                v: chart.v.to_array(),
                normal: chart.normal.to_array(),
                size: extent.map(|extent| (extent / LAMP_TEXEL).ceil() as u32 + 1),
                sides: chart.sides,
            }
        })
        .collect();
    (surfaces, ids)
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/grid.rs"]
mod tests;
