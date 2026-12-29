use p2_math::Vector;

pub const MAX_CORONAS: usize = 64;

pub fn fade_delta(seconds: f32) -> f32 {
    3.0 * seconds
}

#[derive(Debug, Clone)]
pub struct Coronas<K> {
    slots: Vec<Option<(K, f32)>>,
}

impl<K> Default for Coronas<K> {
    fn default() -> Self {
        Self { slots: (0..MAX_CORONAS).map(|_| None).collect() }
    }
}

impl<K: Copy + PartialEq> Coronas<K> {
    pub fn step(&mut self, delta: f32, candidates: impl IntoIterator<Item = K>, mut clear: impl FnMut(K) -> bool) {
        for slot in &mut self.slots {
            if let Some((_, bright)) = slot {
                *bright -= delta;
                if *bright < 0.0 {
                    *slot = None;
                }
            }
        }
        let mut free = 0;
        for key in candidates {
            if !clear(key) {
                continue;
            }
            if let Some((_, bright)) = self.slots.iter_mut().flatten().find(|(k, _)| *k == key) {
                *bright = (*bright + 2.0 * delta).min(1.0);
                continue;
            }
            while free < MAX_CORONAS && self.slots[free].is_some() {
                free += 1;
            }
            if free < MAX_CORONAS {
                self.slots[free] = Some((key, (2.0 * delta).min(1.0)));
            }
        }
    }

    pub fn lit(&self) -> impl Iterator<Item = (K, f32)> + '_ {
        self.slots.iter().flatten().copied()
    }

    pub fn forget(&mut self, key: K) {
        for slot in &mut self.slots {
            if slot.is_some_and(|(k, _)| k == key) {
                *slot = None;
            }
        }
    }
}

/// `LightHue` blended towards white by `LightSaturation` / 255, times the brightness; retail ignores
/// `LightBrightness`, `LightType` and fog.
pub fn corona_color(hue: u8, saturation: u8, bright: f32) -> [f32; 3] {
    crate::lighting::hue_color(hue, saturation).map(|c| c * bright)
}

pub fn within_light_radius(distance: f32, light_radius: f32) -> bool {
    let reach = crate::lighting::light_world_radius(light_radius);
    light_radius == 0.0 || distance * distance < reach * reach
}

pub fn size_factor(distance: f32, light_sizes: Option<(f32, f32)>) -> f32 {
    let (min, max) = match light_sizes {
        Some((min, max)) => {
            let min = (min / 10.0).max(0.01);
            (min, (max / 10.0).max(min))
        }
        None => (0.01, 1000.0),
    };
    let factor = distance / 1000.0;
    if min <= factor { factor.min(max) } else { min }
}

pub fn non_square(draw_scale3d: [f32; 3]) -> bool {
    draw_scale3d[0] != draw_scale3d[1] && draw_scale3d[2] > 0.0
}

pub fn non_square_scale(front: Vector, x: Vector, y: Vector) -> f32 {
    ((1.0 - front.dot(x).abs()) * (1.0 - front.dot(y).abs())).sqrt()
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-render-cpu/corona.rs"]
mod tests;
