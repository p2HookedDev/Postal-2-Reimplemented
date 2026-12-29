use p2_assets::Model;
use p2_math::Vector;

use crate::lighting::{LightEffect, LightType, MAX_HARDWARE_LIGHTS, MeshLight, SUN_DISTANCE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walls {
    Checked,
    Ignored,
}

pub fn leaf_lights(model: &Model, leaves: &[usize]) -> Vec<i32> {
    let mut listed = Vec::new();
    for leaf in leaves.iter().filter_map(|&leaf| model.leaves.get(leaf)) {
        let start = usize::try_from(leaf.permeating).ok();
        let lights = start.and_then(|start| model.lights.get(start..)).unwrap_or_default();
        for &light in lights.iter().take_while(|&&light| light != 0) {
            if !listed.contains(&light) {
                listed.push(light);
            }
        }
    }
    listed
}

pub fn leaves_ambient(model: &Model, leaves: &[usize], zone_ambients: &[[f32; 3]]) -> [f32; 3] {
    let mut zones: Vec<usize> = Vec::new();
    for zone in leaves.iter().filter_map(|&leaf| model.leaves.get(leaf)).filter_map(|leaf| usize::try_from(leaf.zone).ok()) {
        if zones.len() < 4 && !zones.contains(&zone) {
            zones.push(zone);
        }
    }
    zones.iter().map(|&zone| zone_ambients.get(zone).copied().unwrap_or_default()).fold([0.0; 3], |a, b| [0, 1, 2].map(|i| a[i].max(b[i])))
}

pub fn relevant_lights<'a>(model: &Model, candidates: impl IntoIterator<Item = &'a MeshLight>, center: Vector, radius: f32, max: usize, walls: Walls) -> Vec<MeshLight> {
    // A prop centred in solid keeps its lights; what retail's trace answers from inside solid is (unverified).
    let traced = walls == Walls::Checked && p2_collision::point_leaf(model, center).is_some();
    let mut keyed: Vec<(f32, MeshLight)> = candidates
        .into_iter()
        .filter(|light| light.light_type != LightType::None)
        .filter_map(|light| {
            let to_center = center - light.location;
            let (distance_squared, range) = (to_center.dot(to_center), light.world_radius());
            let (key, end) = match light.effect {
                LightEffect::Sunlight => (f32::MAX, center - light.rotation.vector() * SUN_DISTANCE),
                _ if distance_squared > (range + radius) * (range + radius) => return None,
                _ => ((1.0 - distance_squared / (range * range)) * light.brightness, light.location),
            };
            (!traced || light_clear(model, center, end)).then_some((key, *light))
        })
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    keyed.into_iter().take(max.min(MAX_HARDWARE_LIGHTS)).map(|(_, light)| light).collect()
}

/// Level geometry only; the sky's backdrop surfaces let light through (unverified).
fn light_clear(model: &Model, start: Vector, end: Vector) -> bool {
    match p2_collision::line_check_node(model, start, end) {
        None => true,
        Some((_, Some(node))) => p2_collision::is_sky(model, node),
        Some((_, None)) => false,
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-render-cpu/actor_lights.rs"]
mod tests;
