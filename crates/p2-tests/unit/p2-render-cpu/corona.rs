use super::*;

fn corona_quad(location: [f32; 3], right: [f32; 3], up: [f32; 3], draw_scale: f32, draw_scale3d: [f32; 3], factor: f32) -> [[f32; 3]; 4] {
    let r = right.map(|c| c * draw_scale3d[0] * draw_scale * factor * 512.0);
    let u = up.map(|c| c * draw_scale3d[1] * draw_scale * factor * 512.0);
    let corner = |sr: f32, su: f32| std::array::from_fn(|i| location[i] + sr * r[i] + su * u[i]);
    [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]
}

#[test]
fn a_corona_needs_the_eye_inside_its_light_radius() {
    assert!(within_light_radius(599.0, 23.0));
    assert!(!within_light_radius(600.0, 23.0));
    assert!(within_light_radius(100_000.0, 0.0));
}

#[test]
fn a_seen_corona_lights_in_a_third_of_a_second_and_fades_as_fast() {
    let mut coronas = Coronas::default();
    let delta = fade_delta(1.0 / 30.0);
    for _ in 0..8 {
        coronas.step(delta, [7], |_| true);
    }
    let bright = coronas.lit().next().map_or(0.0, |(_, b)| b);
    assert!((bright - 0.9).abs() < 1e-4, "{bright}");
    coronas.step(delta, [7], |_| true);
    coronas.step(delta, [7], |_| true);
    assert_eq!(coronas.lit().next(), Some((7, 1.0)));
    for _ in 0..10 {
        coronas.step(delta, [7], |_| false);
    }
    assert!(coronas.lit().next().is_none_or(|(_, b)| b < 1e-4));
    coronas.step(delta, [7], |_| false);
    assert_eq!(coronas.lit().next(), None);
}

#[test]
fn slots_are_capped_and_reused() {
    let mut coronas = Coronas::default();
    coronas.step(0.1, 0..100, |_| true);
    assert_eq!(coronas.lit().count(), MAX_CORONAS);
    coronas.forget(3);
    coronas.step(0.1, [500], |_| true);
    assert_eq!(coronas.lit().nth(3), Some((500, 0.2)));
}

#[test]
fn colour_is_hue_blended_to_white_by_saturation() {
    assert_eq!(corona_color(0, 0, 1.0), [1.0, 0.0, 0.0]);
    assert_eq!(corona_color(0, 255, 0.5), [0.5, 0.5, 0.5]);
    assert_eq!(corona_color(255, 0, 1.0), [1.0, 0.0, 0.0]);
    assert_eq!(corona_color(170, 0, 1.0), [0.0, 0.0, 1.0]);
}

#[test]
fn size_grows_with_distance_between_the_limits() {
    assert_eq!(size_factor(500.0, None), 0.5);
    assert_eq!(size_factor(1.0, None), 0.01);
    assert_eq!(size_factor(5000.0, Some((0.0, 20.0))), 2.0);
    assert_eq!(size_factor(100.0, Some((5.0, 20.0))), 0.5);
    assert_eq!(size_factor(5000.0, Some((5.0, 1.0))), 0.5);
}

#[test]
fn quad_spans_draw_scale_times_512_times_the_factor() {
    let quad = corona_quad([0.0, 0.0, 100.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 0.5, [1.0, 2.0, 1.0], 0.125);
    assert_eq!(quad[0], [0.0, -32.0, 36.0]);
    assert_eq!(quad[1], [0.0, 32.0, 36.0]);
    assert_eq!(quad[2], [0.0, 32.0, 164.0]);
    assert!(non_square([1.0, 2.0, 1.0]) && !non_square([1.0, 1.0, 1.0]) && !non_square([1.0, 2.0, 0.0]));
    assert_eq!(non_square_scale([1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into(), [0.0, 0.0, 1.0].into()), 1.0);
    assert_eq!(non_square_scale([1.0, 0.0, 0.0].into(), [1.0, 0.0, 0.0].into(), [0.0, 0.0, 1.0].into()), 0.0);
}
