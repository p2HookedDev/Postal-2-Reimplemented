const SEEDS: u32 = 1023;

pub(super) fn puddle_seed(emitter: u32) -> u32 {
    emitter % SEEDS + 1
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/liquid_flow.rs"]
mod tests;
