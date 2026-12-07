use p2_assets::WetParams;

use crate::procedural::WaterSim;

// Retail never fills a wave texture's render table, so every texel it draws is palette index 0 (unverified: transient fields start zeroed).
const RENDER_TABLE: [u8; 1024] = [0; 1024];

impl WaterSim {
    pub fn wave(params: &WetParams, width: u32, height: u32) -> Option<Self> {
        Self::with_render_table(width, height, params, RENDER_TABLE)
    }
}

#[cfg(test)]
mod tests {
    use p2_assets::WaterDrop;

    use super::*;

    fn params(drops: Vec<WaterDrop>) -> WetParams {
        WetParams { wave_amp: 128, drops }
    }

    #[test]
    fn a_flat_pool_shows_a_flat_picture() {
        let mut sim = WaterSim::wave(&params(Vec::new()), 16, 16).unwrap();
        for _ in 0..4 {
            sim.step();
        }
        assert_eq!(sim.rendered().len(), 256);
        assert!(sim.rendered().iter().all(|&i| i == 0));
    }

    #[test]
    fn a_drop_moves_the_water_but_the_empty_render_table_hides_it() {
        let drop = WaterDrop { kind: 0, x: 3, y: 3, d: 255, ..WaterDrop::default() };
        let mut wave = WaterSim::wave(&params(vec![drop]), 16, 16).unwrap();
        let mut lit = WaterSim::with_render_table(16, 16, &params(vec![drop]), std::array::from_fn(|i| i as u8)).unwrap();
        for _ in 0..6 {
            wave.step();
            lit.step();
        }
        assert!(wave.rendered().iter().all(|&i| i == 0));
        assert!(lit.rendered().iter().any(|&i| i != 0));
    }

    #[test]
    fn small_or_uneven_sizes_never_draw() {
        assert!(WaterSim::wave(&params(Vec::new()), 4, 16).is_none());
        assert!(WaterSim::wave(&params(Vec::new()), 16, 4).is_none());
        assert!(WaterSim::wave(&params(Vec::new()), 24, 16).is_none());
    }
}
