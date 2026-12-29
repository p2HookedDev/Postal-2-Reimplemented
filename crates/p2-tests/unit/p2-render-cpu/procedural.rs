use super::*;

fn params(drops: Vec<WaterDrop>) -> WetParams {
    WetParams { wave_amp: 128, drops }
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
fn fluid_interpolates_the_height_on_both_halves_of_the_water_grid() {
    let drop = WaterDrop { kind: 0, x: 1, y: 1, d: 255, ..WaterDrop::default() };
    let mut surface = WaterSim::fluid(&params(vec![drop]), 8, 8).unwrap();
    surface.step();
    let rows = surface.rendered().as_chunks::<8>().0;
    assert_eq!(rows[0], [143, 159, 143, 128, 143, 159, 143, 128]);
    assert_eq!(rows[1], [159, 191, 159, 128, 159, 191, 159, 128]);
    assert_eq!(rows[2], rows[0]);
    assert_eq!(rows[7], [128; 8]);
    surface.step();
    let rows = surface.rendered().as_chunks::<8>().0;
    assert_eq!(rows[0], [159; 8]);
    assert_eq!(rows[1], [159, 167, 175, 167, 159, 167, 175, 167]);
    assert_eq!(rows[2], [159, 175, 191, 175, 159, 175, 191, 175]);
    assert_eq!(rows[7], [143; 8]);
}

#[test]
fn fluid_keeps_the_fraction_below_the_middle_level_and_ignores_wave_strength() {
    let drop = WaterDrop { kind: 0, x: 1, y: 1, d: 127, ..WaterDrop::default() };
    for wave_amp in [0, 255] {
        let mut sim = WaterSim::fluid(&WetParams { wave_amp, drops: vec![drop] }, 8, 16).unwrap();
        sim.step();
        assert_eq!(sim.rendered().len(), 128);
        assert_eq!(&sim.rendered()[..8], [127, 127, 127, 128, 127, 127, 127, 128]);
        assert_eq!(&sim.rendered()[120..], [128; 8]);
    }
    assert!(WaterSim::fluid(&params(Vec::new()), 4, 8).is_none());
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
