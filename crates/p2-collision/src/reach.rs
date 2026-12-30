use p2_assets::Model;
use p2_math::Vector;

use crate::{point_solid, point_zone};

pub fn light_zones(model: &Model, start: Vector, radius: f32) -> Vec<u8> {
    if point_solid(model, start) {
        return Vec::new();
    }
    let own = point_zone(model, start);
    if own == 0 && !model.zones.is_empty() {
        return Vec::new();
    }
    let near_portals: Vec<[u8; 2]> = model
        .nodes
        .iter()
        .filter(|node| node.is_portal(&model.surfaces))
        .filter(|node| {
            let corners = model.verts.iter().skip(node.vert_pool).take(usize::from(node.num_vertices)).filter_map(|vert| model.points.get(vert.point));
            let (sum, count) = corners.clone().fold((Vector::default(), 0.0), |(sum, count), &corner| (sum + Vector::from(corner), count + 1.0));
            if count == 0.0 {
                return false;
            }
            let middle = sum * (1.0 / count);
            let size = corners.map(|&corner| (Vector::from(corner) - middle).size()).fold(0.0, f32::max);
            (middle - start).size() <= radius + size
        })
        .map(|node| node.zones)
        .collect();
    let mut zones = vec![own];
    let mut next = 0;
    while let Some(&zone) = zones.get(next) {
        next += 1;
        for &[a, b] in &near_portals {
            let other = if a == zone {
                b
            } else if b == zone {
                a
            } else {
                continue;
            };
            if !zones.contains(&other) {
                zones.push(other);
            }
        }
    }
    zones
}

const ZONE_RADIUS_FACTOR: f64 = 0.85;

pub fn radius_multiplier(pass: u8) -> f32 {
    match pass {
        0 => 1.0,
        u8::MAX => 0.0,
        _ => ZONE_RADIUS_FACTOR.powf(f64::from(pass) * f64::from(pass)) as f32,
    }
}

pub(crate) const MAX_ZONES: usize = u8::MAX as usize + 1;

/// Each entry is the first pass that links the row's zone to the column's, not a count of zones crossed.
pub fn zone_hops(model: &Model) -> Vec<u8> {
    let count = model.zones.len().clamp(1, MAX_ZONES);
    let mut links = vec![[0; 4]; count];
    for (row, zone) in links.iter_mut().zip(&model.zones) {
        *row = zone.connectivity;
    }
    let mut next = vec![[0; 4]; count];
    let mut hops = vec![u8::MAX; count * count];
    for own in hops.iter_mut().step_by(count + 1) {
        *own = 0;
    }
    for pass in 1..u8::MAX {
        for (from, row) in hops.chunks_exact_mut(count).enumerate() {
            let expanded = &mut next[from];
            *expanded = [0; 4];
            for (to, hop) in row.iter_mut().enumerate() {
                if links[from][to / 64] & (1 << (to % 64)) == 0 {
                    continue;
                }
                *hop = (*hop).min(pass);
                for (word, via) in expanded.iter_mut().zip(links[to]) {
                    *word |= via;
                }
            }
        }
        // A pass with no new pairs can still change which links the next pass can follow.
        if next == links {
            break;
        }
        std::mem::swap(&mut links, &mut next);
    }
    hops
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-collision/reach.rs"]
mod tests;
