use super::*;

#[test]
fn msvc_sequence() {
    let mut rng = Rng::new(1);
    assert_eq!([rng.rand(), rng.rand(), rng.rand()], [41, 18467, 6334]);
}

#[test]
fn srand_is_mantissa_of_lcg() {
    let mut rng = SRand::new(0);
    assert_eq!(rng.frand(), f32::from_bits(0x3f80_0000 | 0x19_636b) - 1.0);
    let values: Vec<f32> = (0..1000).map(|_| rng.frand()).collect();
    assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
}
