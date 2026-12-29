use super::*;

#[test]
fn disabling_fractal_animation_primes_the_wet_surface_and_holds_its_clock() {
    let source = Mip { width: 16, height: 16, data: (0..256).map(|i| (i % 16) as u8).collect() };
    let drop = p2_assets::WaterDrop { kind: 0, x: 3, y: 3, d: 255, ..Default::default() };
    let params = WetParams { wave_amp: 128, drops: vec![drop] };
    for (count, steps) in [(0, 48), (64, 64)] {
        let mut reference = WetSim::new(&params, 16, 16, &source).unwrap();
        let mut sim = ProceduralSim::Wet(Box::new(reference.clone()));
        assert_eq!(sim.prime(count, true), steps);
        for _ in 0..steps {
            reference.step();
        }
        assert_eq!(sim.indices(), reference.indices());
        assert_ne!(sim.indices(), source.data);
        let mut animation = ProceduralSource { sim, masked: false, palette: Vec::new(), clock: FlipbookClock::new(1, 0.0, 30.0) };
        assert!(!animation.tick(1.0, true));
        assert_eq!(animation.sim.indices(), reference.indices());
        assert!(!animation.tick(0.01, false));
        assert!(animation.tick(0.03, false));
        reference.step();
        assert_eq!(animation.sim.indices(), reference.indices());
    }
}
