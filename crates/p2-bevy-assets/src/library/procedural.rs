use super::*;
use p2_assets::{MaterialClass, WetParams, read_fire_params, read_ice_params};
use p2_render_cpu::{FireSim, IceSim, WaterSim, WetSim};

const MIN_FRAME_RATE: &str = "MinFrameRate";
const MAX_FRAME_RATE: &str = "MaxFrameRate";
const PRIME_COUNT: &str = "PrimeCount";
const STILL_PRIME_STEPS: u8 = 48;
const CONSTANT_TIME_STEP: f32 = 1.0 / 120.0;

#[derive(Clone, Copy)]
enum ProceduralKind {
    Fire,
    Ice,
    Water(fn(&WetParams, u32, u32) -> Option<WaterSim>),
}

impl ProceduralKind {
    fn from_class(name: &str) -> Option<Self> {
        Some(match MaterialClass::from_name(name)? {
            MaterialClass::FireTexture => Self::Fire,
            MaterialClass::IceTexture => Self::Ice,
            MaterialClass::WaveTexture => Self::Water(WaterSim::wave),
            MaterialClass::FluidTexture => Self::Water(WaterSim::fluid),
            _ => return None,
        })
    }
}

enum ProceduralSim {
    Fire(Box<FireSim>),
    Ice(IceSim),
    Water(Box<WaterSim>),
    Wet(Box<WetSim>),
}

impl ProceduralSim {
    fn prime(&mut self, count: u8, still: bool) -> u8 {
        let steps = if still { count.max(STILL_PRIME_STEPS) } else { count };
        for _ in 0..steps {
            self.step();
        }
        steps
    }

    fn step(&mut self) {
        match self {
            Self::Fire(fire) => fire.step(),
            Self::Ice(ice) => ice.render(CONSTANT_TIME_STEP),
            Self::Water(water) => water.step(),
            Self::Wet(wet) => wet.step(),
        }
    }

    fn indices(&self) -> &[u8] {
        match self {
            Self::Fire(fire) => fire.indices(),
            Self::Ice(ice) => ice.indices(),
            Self::Water(water) => water.rendered(),
            Self::Wet(wet) => wet.indices(),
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
    pub(super) fn tick(&mut self, seconds: f32, no_fractal_anim: bool) -> bool {
        if no_fractal_anim {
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

fn write_indices(indices: &[u8], masked: bool, palette: &[[u8; 4]], data: &mut [u8]) {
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
        let sim = match kind {
            ProceduralKind::Fire => {
                let params = self.with_objects(id, |objects, source| read_fire_params(objects, source, export).ok())?;
                ProceduralSim::Fire(Box::new(FireSim::new(&params, width, height)?))
            }
            ProceduralKind::Water(build) => {
                let params = self.with_objects(id, |objects, source| read_wet_params(objects, source, export).ok())?;
                ProceduralSim::Water(Box::new(build(&params, width, height)?))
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
                palette = source.palette.clone()?;
                ProceduralSim::Ice(IceSim::new(&params, width, height, &glass, source.texture.mips.first()?)?)
            }
        };
        self.fractal_picture((id, export), sim, &parsed.texture, [width, height], palette)
    }

    pub(super) fn wet_picture(&mut self, wet: MaterialId, bitmap: MaterialId) -> Option<Picture> {
        let params = self.with_objects(wet.0, |objects, source| read_wet_params(objects, source, wet.1).ok())?;
        let size = self.texture_at(wet.0, wet.1).and_then(|wet| wet.texture.mips.first().map(|mip| [mip.width, mip.height]));
        let parsed = self.texture_at(bitmap.0, bitmap.1)?;
        let palette = parsed.palette.as_ref().filter(|_| parsed.texture.format == TextureFormat::P8)?.clone();
        let mip = parsed.texture.mips.first()?;
        let [width, height] = size.unwrap_or([mip.width, mip.height]);
        let sim = ProceduralSim::Wet(Box::new(WetSim::new(&params, width, height, mip)?));
        self.fractal_picture(wet, sim, &parsed.texture, [width, height], palette)
    }

    fn fractal_picture(&mut self, (id, export): MaterialId, mut sim: ProceduralSim, texture: &Texture, [width, height]: [u32; 2], palette: Vec<[u8; 4]>) -> Option<Picture> {
        let (rates, prime_count) = self.with_objects(id, |objects, source| {
            let object = objects.read(source, export).ok()?;
            Some(((object.float(MIN_FRAME_RATE), object.float(MAX_FRAME_RATE)), object.byte(PRIME_COUNT)))
        })?;
        let steps = sim.prime(prime_count, crate::texture_quality().no_fractal_anim);
        let first = if steps == 0 && !matches!(sim, ProceduralSim::Wet(_)) { texture.mips.first()?.data.clone() } else { sim.indices().to_vec() };
        let mips = vec![Mip { width, height, data: first }];
        let image = texture_image(&Texture { mips, ..texture.clone() }, Some(palette.as_slice()), TextureDecode::Rgba)?;
        let clock = FlipbookClock::new(1, rates.0, rates.1);
        Some(Picture::new(image, Some(ProceduralSource { sim, masked: texture.masked, palette, clock })))
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-assets/library/procedural.rs"]
mod tests;
