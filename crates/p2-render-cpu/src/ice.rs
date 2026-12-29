use p2_assets::{IceParams, Mip, PanningType, TimingType};

const MIN_SIZE: u32 = 8;
const PAN_RATE: f32 = 2.0;
const COUNT_RATE: f32 = 120.0;
const WAVE_RATE: f32 = 0.0012;
const GESTATION_RATE: f32 = 0.0011;

#[derive(Debug, Clone)]
struct Live {
    glass: Vec<u8>,
    source: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct IceSim {
    width: usize,
    height: usize,
    live: Option<Live>,
    ice: IceParams,
    drawn: Option<[i32; 2]>,
    indices: Vec<u8>,
}

impl IceSim {
    pub fn new(params: &IceParams, width: u32, height: u32, glass: &Mip, source: &Mip) -> Option<Self> {
        let sizes = [width, height, source.width, source.height];
        if width < MIN_SIZE || height < MIN_SIZE || !sizes.iter().all(|n| n.is_power_of_two()) {
            return None;
        }
        let (shift_x, shift_y) = (width.ilog2().checked_sub(source.width.ilog2())?, height.ilog2().checked_sub(source.height.ilog2())?);
        let area = width.checked_mul(height)? as usize;
        if source.data.len() < source.width.checked_mul(source.height)? as usize {
            return None;
        }
        let fits = |mip: &Mip| mip.width == width && mip.height == height && mip.data.len() >= area;
        let live = (fits(source) && fits(glass)).then(|| Live { glass: glass.data[..area].to_vec(), source: source.data[..area].to_vec() });
        let indices = if live.is_some() {
            vec![0; area]
        } else {
            (0..height).flat_map(|y| (0..width).map(move |x| source.data[((y >> shift_y) * source.width + (x >> shift_x)) as usize])).collect()
        };
        Some(Self { width: width as usize, height: height as usize, live, ice: params.clone(), drawn: None, indices })
    }

    pub fn per_frame(&self) -> bool {
        self.ice.time_method == TimingType::RealTimeScroll
    }

    pub fn indices(&self) -> &[u8] {
        &self.indices
    }

    pub fn render(&mut self, seconds: f32) {
        if self.live.is_none() {
            return;
        }
        self.move_ice_position(seconds);
        let position = [self.ice.u_position.round_ties_even() as i32, self.ice.v_position.round_ties_even() as i32];
        if self.drawn == Some(position) {
            return;
        }
        self.drawn = Some(position);
        self.blit(position);
    }

    fn move_ice_position(&mut self, seconds: f32) {
        let ice = &mut self.ice;
        let speed = seconds * PAN_RATE;
        ice.master_count += seconds * COUNT_RATE;
        ice.u_displace -= f32::from(ice.horiz_pan_speed.wrapping_sub(0x80) as i8) * speed;
        ice.v_displace += f32::from(ice.vert_pan_speed.wrapping_sub(0x80) as i8) * speed;
        let Some(style) = ice.panning_style else {
            return;
        };
        let swing = |rate: f32, wave: fn(f64) -> f64, scale: f64| {
            let angle = (f32::from(ice.frequency) + 1.0) * ice.master_count * rate;
            (((f64::from(ice.amplitude) + 1.0) * scale * wave(f64::from(angle))) as f32).round_ties_even()
        };
        // The circular cosine's amplitude scale of 1 is (unverified).
        let (u, v) = match style {
            PanningType::Linear => (0.0, 0.0),
            PanningType::Circular => (swing(WAVE_RATE, f64::sin, 1.0), swing(WAVE_RATE, f64::cos, 1.0)),
            PanningType::Gestation => (swing(WAVE_RATE, f64::sin, 1.0), swing(GESTATION_RATE, f64::cos, 1.0)),
            PanningType::WavyX => (swing(WAVE_RATE, f64::sin, 0.5), 0.0),
            PanningType::WavyY => (0.0, swing(WAVE_RATE, f64::cos, 0.5)),
        };
        ice.u_position = u + ice.u_displace;
        ice.v_position = v + ice.v_displace;
    }

    fn blit(&mut self, [u, v]: [i32; 2]) {
        let Some(live) = &self.live else {
            return;
        };
        let (w, u_mask, v_mask) = (self.width, self.width - 1, self.height - 1);
        let (du, dv) = (u as usize & u_mask, v as usize & v_mask);
        for (y, row) in self.indices.chunks_exact_mut(w).enumerate() {
            let moved = ((dv + y) & v_mask) * w;
            for (x, out) in row.iter_mut().enumerate() {
                *out = if self.ice.move_ice {
                    live.source[y * w + ((usize::from(live.glass[moved + ((x + du) & u_mask)]) + x) & u_mask)]
                } else {
                    live.source[moved + ((usize::from(live.glass[y * w + x]) + x + du) & u_mask)]
                };
            }
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-render-cpu/ice.rs"]
mod tests;
