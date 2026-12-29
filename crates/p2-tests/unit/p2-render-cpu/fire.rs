use super::*;

fn params(render_heat: u8, rising: bool, sparks: Vec<Spark>) -> FireParams {
    FireParams { render_heat, rising, sparks_limit: 64, num_sparks: sparks.len() as i32, sparks }
}

fn at(sim: &FireSim, x: usize, y: usize) -> u8 {
    sim.indices()[y * sim.width + x]
}

#[test]
fn render_table_follows_render_heat() {
    let hot = render_table(255);
    assert_eq!([hot[0], hot[4], hot[1020]], [1, 2, 255]);
    let cold = render_table(0);
    assert_eq!([cold[0], cold[1020]], [0, 240]);
    assert_eq!(render_table(239)[255], 63);
}

#[test]
fn a_cold_fire_without_sparks_stays_black() {
    for rising in [false, true] {
        let mut sim = FireSim::new(&params(200, rising, Vec::new()), 16, 16).unwrap();
        for _ in 0..8 {
            sim.step();
        }
        assert!(sim.indices().iter().all(|&t| t == 0));
    }
}

#[test]
fn rising_heat_climbs_two_rows_a_step_and_still_heat_spreads_in_place() {
    let pulse = Spark { kind: SparkKind::Pulse as u8, heat: 255, x: 8, y: 8, ..Spark::default() };
    let mut still = FireSim::new(&params(239, false, vec![pulse]), 16, 16).unwrap();
    still.step();
    assert_eq!([at(&still, 8, 7), at(&still, 8, 8), at(&still, 8, 6)], [63, 79, 0]);
    let mut rising = FireSim::new(&params(239, true, vec![pulse]), 16, 16).unwrap();
    rising.step();
    assert_eq!([at(&rising, 8, 6), at(&rising, 8, 7), at(&rising, 8, 8)], [63, 63, 0]);
    assert!((9..16).all(|y| (0..16).all(|x| at(&rising, x, y) == 0)));
}

#[test]
fn children_stay_within_the_spark_limit() {
    let blaze = Spark { kind: SparkKind::Blaze as u8, heat: 200, x: 4, y: 12, c: 0, d: 0, ..Spark::default() };
    let mut sim = FireSim::new(&FireParams { sparks_limit: 8, ..params(239, true, vec![blaze]) }, 16, 16).unwrap();
    for _ in 0..64 {
        sim.step();
        assert!(sim.num <= sim.sparks.len());
    }
    assert_eq!(sim.sparks.len(), 8);
    assert!(sim.num > 1);
}

#[test]
fn sphere_lightning_draws() {
    let ball = Spark { kind: SparkKind::SphereLightning as u8, heat: 200, x: 16, y: 16, c: 40, d: 0, ..Spark::default() };
    let mut sim = FireSim::new(&params(239, false, vec![ball]), 32, 32).unwrap();
    for _ in 0..4 {
        sim.step();
    }
    assert!(sim.indices().iter().any(|&t| t != 0));
}

#[test]
fn a_small_spark_limit_is_raised_to_four() {
    let sim = FireSim::new(&FireParams { sparks_limit: 1, ..params(0, false, vec![Spark::default(); 2]) }, 8, 8).unwrap();
    assert_eq!((sim.sparks.len(), sim.num), (4, 2));
}

#[test]
fn small_or_uneven_sizes_never_draw() {
    let p = params(0, false, Vec::new());
    assert!(FireSim::new(&p, 4, 16).is_none());
    assert!(FireSim::new(&p, 16, 12).is_none());
    assert!(FireSim::new(&p, 8, 8).is_some());
}
