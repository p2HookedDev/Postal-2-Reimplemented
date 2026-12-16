use bevy::math::Vec3;

/// Must match `lamp_loop.wesl`.
pub(crate) const LAMP_SOURCE_SHARE: f32 = 0.08;
const CORONA_SHARE: f32 = 0.05;
const LARGEST_SHARE: f32 = 0.25;
/// The longest side a fixture's box may have: a lamp fitting, not a street lamp's pole or a duct.
const FIXTURE_MOST: f32 = 128.0;
const FIXTURE_REACH: f32 = 8.0;
const BULB_SIZE: f32 = 12.0;
/// A fill lamp is wide and dim: mappers set one beside a fixture's bright lamp, or alone to lift a room.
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

/// The size of the light a lamp's shadow is cast from: its fixture, else its corona, else a fill lamp's share of its
/// radius, else a bulb.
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

/// A fixture's light: the mean of its box's two longest sides, the face the light leaves by.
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

/// Lamps of one fixture this close cast one shadow: mappers pair a bright spot with a dim wide fill a few units off,
/// and a shadow from each reads as a doubled edge.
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
mod tests {
    use super::*;

    #[test]
    fn the_fixture_comes_before_the_corona_and_the_radius() {
        assert_eq!(lamp_size(1000.0, Some(640.0), Some(24.0)), 24.0);
        assert_eq!(lamp_size(1000.0, Some(640.0), None), 32.0);
        assert_eq!(lamp_size(1000.0, None, None), 80.0);
        assert_eq!(lamp_size(1000.0, Some(0.0), Some(0.0)), 80.0);
    }

    #[test]
    fn without_a_corona_the_size_is_exactly_the_radius_share_the_shader_falls_back_to() {
        for radius in (0..=4000).map(|step| step as f32 * 2.5) {
            assert_eq!(lamp_size(radius, Some(0.0), None), radius * LAMP_SOURCE_SHARE, "{radius}");
        }
    }

    #[test]
    fn a_size_stays_within_a_share_of_the_radius() {
        assert_eq!(lamp_size(100.0, None, Some(500.0)), 25.0);
        assert_eq!(lamp_size(-5.0, None, None), 0.0);
    }

    #[test]
    fn a_shadow_comes_from_the_fixture_else_the_corona_else_a_fill_share_else_a_bulb() {
        assert_eq!(shadow_size(8025.0, 20.0, 409.6, Some(40.0)), 40.0);
        assert_eq!(shadow_size(8025.0, 20.0, 409.6, None), 409.6 * CORONA_SHARE);
        assert_eq!(shadow_size(8025.0, 20.0, 0.0, None), 8025.0 * LAMP_SOURCE_SHARE, "a wide dim fill lamp");
        assert_eq!(shadow_size(8025.0, 445.0, 0.0, None), BULB_SIZE, "wide but bright");
        assert_eq!(shadow_size(875.0, 20.0, 0.0, None), BULB_SIZE, "dim but small");
        assert_eq!(shadow_size(20.0, 20.0, 0.0, None), 5.0, "never past a quarter of the radius");
    }

    #[test]
    fn only_a_small_mesh_is_a_fixture() {
        let triangle = |far: f32| [[[0.0, 0.0, 0.0], [far, 16.0, 0.0], [0.0, 0.0, 8.0]]];
        assert_eq!(fixture_box(&triangle(64.0)), Some([[0.0; 3], [64.0, 16.0, 8.0]]));
        assert_eq!(fixture_box(&triangle(400.0)), None, "a duct or a pole");
        assert_eq!(fixture_box(&[]), None);
    }

    #[test]
    fn a_lamp_takes_the_nearest_fixture_within_a_few_units() {
        let fixtures = [[[0.0, 0.0, 0.0], [64.0, 16.0, 8.0]], [[100.0, 0.0, 0.0], [110.0, 10.0, 10.0]], [[-2.0, -2.0, -2.0], [70.0, 20.0, 10.0]]];
        assert_eq!(fixture_of([32.0, 8.0, 4.0], &fixtures), Some((0, 40.0)), "inside two boxes: the smaller");
        assert_eq!(fixture_of([105.0, 5.0, 15.0], &fixtures), Some((1, 10.0)), "five units above its box");
        assert_eq!(fixture_of([105.0, 5.0, 30.0], &fixtures), None);
    }

    #[test]
    fn the_lamps_of_one_fixture_cast_from_the_brightest_as_far_as_the_widest() {
        let lamps = [
            ([0.0, 0.0, 0.0], 20.0, Some(7)),
            ([30.0, 0.0, 0.0], 445.0, Some(7)),
            ([60.0, 0.0, 0.0], 30.0, Some(7)),
            ([10.0, 0.0, 0.0], 50.0, Some(8)),
            ([5.0, 0.0, 0.0], 50.0, None),
            ([500.0, 0.0, 0.0], 50.0, Some(7)),
        ];
        let owners = shadow_owners(&lamps);
        assert_eq!(owners, [1, 1, 1, 3, 4, 5], "one fixture's lamps join its brightest; another fixture, none or a far lamp keep their own");
        assert_eq!(shadow_reaches(&[8025.0, 875.0, 8025.0, 100.0, 100.0, 100.0], &owners), [8025.0, 8025.0, 8025.0, 100.0, 100.0, 100.0]);
    }
}
