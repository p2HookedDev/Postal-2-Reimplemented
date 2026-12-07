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
mod tests {
    use super::*;

    fn params(horiz_pan_speed: u8, move_ice: bool) -> IceParams {
        IceParams {
            glass_texture: None,
            source_texture: None,
            panning_style: Some(PanningType::Linear),
            time_method: TimingType::FrameRateSync,
            horiz_pan_speed,
            vert_pan_speed: 0x80,
            frequency: 0,
            amplitude: 0,
            move_ice,
            master_count: 0.0,
            u_displace: 0.0,
            v_displace: 0.0,
            u_position: 0.0,
            v_position: 0.0,
        }
    }

    fn mip(size: u32, texel: impl Fn(u32) -> u8) -> Mip {
        Mip { width: size, height: size, data: (0..size * size).map(texel).collect() }
    }

    fn ramp(size: u32) -> Mip {
        mip(size, |i| (i % size) as u8)
    }

    #[test]
    fn still_ice_blits_once_and_then_keeps_its_picture() {
        let source = ramp(16);
        let mut sim = IceSim::new(&params(0x80, false), 16, 16, &mip(16, |_| 0), &source).unwrap();
        sim.render(0.1);
        assert_eq!(sim.indices(), &source.data[..]);
        sim.indices.fill(7);
        sim.render(0.1);
        assert!(sim.indices().iter().all(|&i| i == 7));
    }

    #[test]
    fn panning_slides_the_source_even_when_the_ice_stays() {
        let mut sim = IceSim::new(&params(0x81, false), 16, 16, &mip(16, |_| 0), &ramp(16)).unwrap();
        sim.render(0.5);
        assert_eq!(&sim.indices()[..3], &[15, 0, 1]);
    }

    #[test]
    fn glass_bytes_offset_the_source_in_both_blits() {
        for move_ice in [false, true] {
            let mut sim = IceSim::new(&params(0x80, move_ice), 16, 16, &mip(16, |_| 2), &ramp(16)).unwrap();
            sim.render(0.0);
            assert_eq!(&sim.indices()[..2], &[2, 3]);
            assert_eq!(sim.indices()[14], 0);
        }
    }

    #[test]
    fn moving_ice_slides_the_glass_and_still_ice_slides_the_source() {
        let glass = mip(16, |i| if i % 16 == 0 { 4 } else { 0 });
        let first_two = |move_ice| {
            let mut sim = IceSim::new(&params(0x81, move_ice), 16, 16, &glass, &ramp(16)).unwrap();
            sim.render(0.5);
            [sim.indices()[0], sim.indices()[1]]
        };
        assert_eq!(first_two(true), [0, 5]);
        assert_eq!(first_two(false), [3, 0]);
    }

    #[test]
    fn wavy_x_swings_by_half_the_amplitude() {
        let params = IceParams { panning_style: Some(PanningType::WavyX), amplitude: 3, master_count: std::f32::consts::FRAC_PI_2 / WAVE_RATE, ..params(0x80, false) };
        let mut sim = IceSim::new(&params, 8, 8, &mip(8, |_| 0), &ramp(8)).unwrap();
        sim.render(0.0);
        assert_eq!(sim.indices()[0], 2);
    }

    #[test]
    fn per_frame_follows_the_time_method() {
        let per_frame = |time_method| IceSim::new(&IceParams { time_method, ..params(0x80, false) }, 8, 8, &mip(8, |_| 0), &ramp(8)).unwrap().per_frame();
        assert!(!per_frame(TimingType::FrameRateSync));
        assert!(per_frame(TimingType::RealTimeScroll));
    }

    #[test]
    fn size_rules_follow_retail() {
        let params = params(0x81, false);
        assert!(IceSim::new(&params, 4, 4, &mip(4, |_| 0), &ramp(4)).is_none());
        assert!(IceSim::new(&params, 8, 8, &mip(8, |_| 0), &ramp(16)).is_none());
        let mut small_source = IceSim::new(&params, 16, 16, &mip(16, |_| 0), &ramp(8)).unwrap();
        small_source.render(0.5);
        assert_eq!(&small_source.indices()[..4], &[0, 0, 1, 1]);
        let mut wrong_glass = IceSim::new(&params, 16, 16, &mip(8, |_| 3), &ramp(16)).unwrap();
        wrong_glass.render(0.5);
        assert_eq!(wrong_glass.indices(), &ramp(16).data[..]);
    }
}
