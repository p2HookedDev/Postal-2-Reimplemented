use bevy::math::Vec3;

/// Must match `lamp_loop.wesl`.
pub(crate) const LAMP_SOURCE_SHARE: f32 = 0.08;
const CORONA_SHARE: f32 = 0.05;
const LARGEST_SHARE: f32 = 0.25;
const FIXTURE_MOST: f32 = 128.0;
const FIXTURE_REACH: f32 = 8.0;
const BULB_SIZE: f32 = 12.0;
const FILL_REACH: f32 = 3000.0;
const FILL_BRIGHTNESS: f32 = 48.0;

pub(crate) fn lamp_size(radius: f32, corona: Option<f32>, fixture: Option<f32>) -> f32 {
    let size = match (fixture, corona) {
        (Some(fixture), _) if fixture > 0.0 => fixture,
        (_, Some(corona)) if corona > 0.0 => corona * CORONA_SHARE,
        _ => radius * LAMP_SOURCE_SHARE,
    };
    size.clamp(0.0, radius.max(0.0) * LARGEST_SHARE)
}

pub(crate) fn shadow_size(radius: f32, brightness: f32, corona: f32, fixture: Option<f32>) -> f32 {
    let fill = radius >= FILL_REACH && brightness <= FILL_BRIGHTNESS;
    match fixture {
        None if corona <= 0.0 && !fill => BULB_SIZE.clamp(0.0, radius.max(0.0) * LARGEST_SHARE),
        _ => lamp_size(radius, Some(corona), fixture),
    }
}

pub(crate) fn fixture_box(triangles: &[[[f32; 3]; 3]]) -> Option<[[f32; 3]; 2]> {
    let (low, high) = triangles.iter().flatten().map(|&point| Vec3::from(point)).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), point| (low.min(point), high.max(point)));
    (low.cmple(high).all() && (high - low).max_element() <= FIXTURE_MOST).then(|| [low.to_array(), high.to_array()])
}

fn fixture_size([low, high]: [[f32; 3]; 2]) -> f32 {
    let mut sides = (Vec3::from(high) - Vec3::from(low)).to_array();
    sides.sort_by(f32::total_cmp);
    0.5 * (sides[1] + sides[2])
}

pub(crate) fn fixture_of(at: [f32; 3], fixtures: &[[[f32; 3]; 2]]) -> Option<(usize, f32)> {
    let at = Vec3::from(at);
    let gap = |[low, high]: [[f32; 3]; 2]| (Vec3::from(low) - at).max(at - Vec3::from(high)).max(Vec3::ZERO).length();
    fixtures
        .iter()
        .enumerate()
        .map(|(index, &fixture)| (gap(fixture), fixture_size(fixture), index))
        .filter(|&(gap, size, _)| gap <= FIXTURE_REACH && size > 0.0)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
        .map(|(_, size, index)| (index, size))
}

const FIXTURE_LAMPS_APART: f32 = 40.0;

pub(crate) fn shadow_owners(lamps: &[([f32; 3], f32, Option<usize>)]) -> Vec<u32> {
    let mut brightest_first: Vec<usize> = (0..lamps.len()).collect();
    brightest_first.sort_by(|&a, &b| lamps[b].1.total_cmp(&lamps[a].1).then(a.cmp(&b)));
    let mut owners: Vec<u32> = (0..lamps.len() as u32).collect();
    let mut heads: Vec<usize> = Vec::new();
    for lamp in brightest_first {
        let (at, _, fixture) = lamps[lamp];
        let apart = |head: usize| Vec3::from(lamps[head].0).distance(Vec3::from(at));
        let shared = heads.iter().copied().filter(|&head| fixture.is_some() && lamps[head].2 == fixture && apart(head) <= FIXTURE_LAMPS_APART);
        match shared.min_by(|&a, &b| apart(a).total_cmp(&apart(b))) {
            Some(head) => owners[lamp] = head as u32,
            None => heads.push(lamp),
        }
    }
    owners
}

pub(crate) fn shadow_reaches(radii: &[f32], owners: &[u32]) -> Vec<f32> {
    let mut reach = radii.to_vec();
    for (&radius, &owner) in radii.iter().zip(owners) {
        reach[owner as usize] = reach[owner as usize].max(radius);
    }
    reach
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/lighting/lamp_size.rs"]
mod tests;
