use super::*;

#[test]
fn spot_lines_need_six_numbers() {
    assert_eq!(parse_spot("1 2 3 0 1 0"), Some(Spot { location: Vector::new(1.0, 2.0, 3.0), forward: Vector::new(0.0, 1.0, 0.0), alone: None }));
    assert_eq!(parse_spot("1 2 3 0 1 0 76").map(|spot| spot.alone), Some(Some(76)));
    assert_eq!(parse_spot("1 2 3 0 1 0 76 9"), None);
    assert_eq!(parse_spot("1 2 3"), None);
    assert_eq!(parse_spot("a 2 3 0 1 0"), None);
}

#[test]
fn the_window_is_1080p_unless_a_size_is_given() {
    let size = |args: &[&str]| spot_check_window(args.iter().map(|arg| (*arg).to_owned())).size;
    assert_eq!(size(&["game", "-spotcheck=spots.txt"]), Some([1920, 1080]));
    assert_eq!(size(&["game", "-spotchecksize=2560x1440"]), Some([2560, 1440]));
    assert_eq!(size(&["game", "-spotchecksize=wide"]), Some([1920, 1080]));
}

#[test]
fn frame_stats_count_spikes_over_twice_the_median() {
    let mut frames = [5.0, 5.0, 5.0, 6.0, 20.0];
    assert_eq!(frame_stats(&mut frames), "frames 5, mean 8.20 ms, p50 5.00, p95 20.00, p99 20.00, max 20.00, over twice the median 1");
}
