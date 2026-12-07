use super::*;
use p2_assets::{read_fire_params, read_ice_params};
use p2_render_cpu::{FireSim, IceSim, WaterSim};

const MIN_FRAME_RATE: &str = "MinFrameRate";
const MAX_FRAME_RATE: &str = "MaxFrameRate";
const PRIME_COUNT: &str = "PrimeCount";
/// With fractal animation off, retail still primes a procedural texture this many steps and then keeps it still.
const STILL_PRIME_STEPS: u8 = 48;
const CONSTANT_TIME_STEP: f32 = 1.0 / 120.0;

#[derive(Clone, Copy)]
enum ProceduralKind {
    Fire,
    Ice,
    Wave,
}

impl ProceduralKind {
    fn from_class(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "firetexture" => Self::Fire,
            "icetexture" => Self::Ice,
            "wavetexture" => Self::Wave,
            _ => return None,
        })
    }
}

enum ProceduralSim {
    Fire(Box<FireSim>),
    Ice(IceSim),
    Wave(Box<WaterSim>),
}

impl ProceduralSim {
    fn step(&mut self) {
        match self {
            Self::Fire(fire) => fire.step(),
            Self::Ice(ice) => ice.render(CONSTANT_TIME_STEP),
            Self::Wave(wave) => wave.step(),
        }
    }

    fn indices(&self) -> &[u8] {
        match self {
            Self::Fire(fire) => fire.indices(),
            Self::Ice(ice) => ice.indices(),
            Self::Wave(wave) => wave.rendered(),
        }
    }
}

pub struct ProceduralSource {
    sim: ProceduralSim,
    masked: bool,
    pub(super) palette: Vec<[u8; 4]>,
    clock: FlipbookClock,
}

impl ProceduralSource {
    pub(super) fn tick(&mut self, seconds: f32) -> bool {
        if crate::texture_quality().no_fractal_anim {
            return false;
        }
        if let ProceduralSim::Ice(ice) = &mut self.sim
            && ice.per_frame()
        {
            ice.render(seconds);
            return true;
        }
        let due = self.clock.tick(seconds);
        if due {
            self.sim.step();
        }
        due
    }

    pub(super) fn write(&self, data: &mut [u8]) {
        write_indices(self.sim.indices(), self.masked, &self.palette, data);
    }
}

pub(super) fn write_indices(indices: &[u8], masked: bool, palette: &[[u8; 4]], data: &mut [u8]) {
    if data.len() < indices.len() * 4 {
        return;
    }
    for (texel, &index) in data.as_chunks_mut::<4>().0.iter_mut().zip(indices) {
        *texel = if masked && index == 0 { [0; 4] } else { palette.get(usize::from(index)).copied().unwrap_or_default() };
    }
}

impl Game {
    pub(super) fn procedural_picture(&mut self, (id, export): (PackageId, usize)) -> Option<Picture> {
        let kind = {
            let (pkg, _) = self.data(id);
            ProceduralKind::from_class(pkg.object_name(pkg.exports.get(export)?.class_index)?)?
        };
        let parsed = self.texture_at(id, export)?;
        let mut palette = parsed.palette.as_ref().filter(|_| parsed.texture.format == TextureFormat::P8)?.clone();
        let (width, height) = parsed.texture.mips.first().map(|mip| (mip.width, mip.height))?;
        let (rates, prime_count) = self.with_objects(id, |objects, source| {
            let object = objects.read(source, export).ok()?;
            Some(((object.float(MIN_FRAME_RATE), object.float(MAX_FRAME_RATE)), object.byte(PRIME_COUNT)))
        })?;
        let mut sim = match kind {
            ProceduralKind::Fire => {
                let params = self.with_objects(id, |objects, source| read_fire_params(objects, source, export).ok())?;
                ProceduralSim::Fire(Box::new(FireSim::new(&params, width, height)?))
            }
            ProceduralKind::Wave => {
                let params = self.with_objects(id, |objects, source| read_wet_params(objects, source, export).ok())?;
                ProceduralSim::Wave(Box::new(WaterSim::wave(&params, width, height)?))
            }
            ProceduralKind::Ice => {
                let params = self.with_objects(id, |objects, source| read_ice_params(objects, source, export).ok())?;
                let mut texture = |reference: Option<i32>| {
                    let (id, export) = self.export_of(id, reference?)?;
                    self.texture_at(id, export)
                };
                let source = texture(params.source_texture)?;
                let glass = texture(params.glass_texture).and_then(|glass| glass.texture.mips.first().cloned());
                let glass = glass.unwrap_or(Mip { width: 0, height: 0, data: Vec::new() });
                // The ice draws in its source's colours: retail copies the source palette onto the ice texture.
                palette = source.palette.clone()?;
                ProceduralSim::Ice(IceSim::new(&params, width, height, &glass, source.texture.mips.first()?)?)
            }
        };
        let no_fractal_anim = crate::texture_quality().no_fractal_anim;
        let steps = if no_fractal_anim { prime_count.max(STILL_PRIME_STEPS) } else { prime_count };
        for _ in 0..steps {
            sim.step();
        }
        let first = if steps == 0 { parsed.texture.mips[0].data.clone() } else { sim.indices().to_vec() };
        let mips = vec![Mip { width, height, data: first }];
        let image = texture_image(&Texture { mips, ..parsed.texture.clone() }, Some(palette.as_slice()), TextureDecode::Rgba)?;
        let clock = FlipbookClock::new(1, rates.0, rates.1);
        Some(Picture::new(image, Some(ProceduralSource { sim, masked: parsed.texture.masked, palette, clock })))
    }
}
