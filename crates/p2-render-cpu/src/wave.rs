use p2_assets::WetParams;

use crate::procedural::WaterSim;

const RENDER_TABLE: [u8; 1024] = [0; 1024];

impl WaterSim {
    pub fn wave(params: &WetParams, width: u32, height: u32) -> Option<Self> {
        Self::with_render_table(width, height, params, RENDER_TABLE)
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-render-cpu/wave.rs"]
mod tests;
