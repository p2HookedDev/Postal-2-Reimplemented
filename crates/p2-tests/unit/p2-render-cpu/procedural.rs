use super::*;

fn params(drops: Vec<WaterDrop>) -> WetParams {
    WetParams { wave_amp: 128, drops }
}

#[test]
fn the_wet_clock_steps_thirty_times_a_second_and_owes_at_most_one_step() {
    let mut clock = WetClock::default();
    assert!(!clock.tick(0.02));
    assert!(clock.tick(0.02));
    assert!(clock.tick(1.0));
    assert!(clock.tick(0.0));
    assert!(!clock.tick(0.0));
}

#[test]
fn sine_table_matches_retail_endpoints() {
    let table = sine_table();
    assert_eq!([table[0], table[64], table[128], table[192]], [127, 255, 127, 0]);
}

#[test]
fn damping_table_keeps_a_flat_pool_flat() {
    assert_eq!(damp(256), 128);
    assert_eq!(damp(-512), 0);
    assert_eq!(damp(1020), 255);
}

#[test]
fn flat_pool_has_no_displacement() {
    let mut sim = WaterSim::new(16, 16, &params(Vec::new())).unwrap();
    for _ in 0..4 {
        sim.step();
    }
    assert!(sim.rendered().iter().all(|&d| d == 0));
    assert!(sim.waves.iter().all(|&w| w == LEVEL));
}

#[test]
fn a_drop_makes_ripples_that_move_the_source() {
    let drop = WaterDrop { kind: 0, x: 3, y: 3, d: 255, ..WaterDrop::default() };
    let source = Mip { width: 16, height: 16, data: (0..256).map(|i| (i % 16) as u8).collect() };
    let mut sim = WetSim::new(&params(vec![drop]), 16, 16, &source).unwrap();
    assert_eq!(sim.indices(), &source.data[..]);
    for _ in 0..6 {
        sim.step();
    }
    assert_ne!(sim.indices(), &source.data[..]);
}

#[test]
fn smaller_source_disables_the_effect() {
    let source = Mip { width: 8, height: 8, data: vec![0; 64] };
    assert!(WetSim::new(&params(Vec::new()), 16, 16, &source).is_none());
}

#[test]
fn larger_source_is_sampled_down() {
    let source = Mip { width: 16, height: 16, data: (0..256).map(|i| (i % 16) as u8).collect() };
    let sim = WetSim::new(&params(Vec::new()), 8, 8, &source).unwrap();
    assert_eq!(&sim.indices()[..4], &[0, 0, 1, 1]);
}
