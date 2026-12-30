use super::*;
use super::combiner::colour_textures;
use crate::texture::{premultiply, replace_alpha, rgba_mips, stage_texels, texture_to_masked_ui_image, texture_to_ui_image, ui_image};
use p2_assets::{FrameBufferBlending, GlowLayer, MaterialClass, TexelMap, sample_nearest};
use p2_math::mul_byte_round;

struct Frame {
    size: [u32; 2],
    pixels: Vec<[u8; 4]>,
    bitmap: Option<Arc<ParsedTexture>>,
}

impl Frame {
    fn view(&self) -> (u32, u32, &[[u8; 4]]) {
        (self.size[0], self.size[1], &self.pixels)
    }

    fn tint(&mut self, color: [u8; 4]) {
        for pixel in &mut self.pixels {
            tint_texel(pixel, color);
        }
    }

    fn clamp(&self) -> [bool; 2] {
        self.bitmap.as_ref().map_or([false; 2], |bitmap| bitmap.texture.clamp)
    }

    fn into_image(self) -> Image {
        let Self { size: [w, h], pixels, bitmap } = self;
        rgba_mips(w, h, pixels, bitmap.as_ref().map(|bitmap| &bitmap.texture))
    }
}

fn tint_texel(texel: &mut [u8; 4], color: [u8; 4]) {
    for (value, factor) in texel.iter_mut().zip(color) {
        *value = mul_byte_round(*value, factor);
    }
}

impl Picture {
    /// `change` always sees red first. Raw 32 bit images and their frames store blue first, palettes never do.
    fn map_colours(&mut self, change: impl Fn([u8; 4]) -> [u8; 4]) {
        let blue_first = self.image.texture_descriptor.format == wgpu_types::TextureFormat::Bgra8UnormSrgb;
        self.map_texels(|texel| {
            if blue_first {
                texel.swap(0, 2);
            }
            *texel = change(*texel);
            if blue_first {
                texel.swap(0, 2);
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColourInputs {
    Reflection,
    Constants,
    Bitmaps,
}

fn flat_colour(program: &StageProgram<StageInput>) -> Option<(&StageInput, ColourInputs)> {
    let reflected = |input: &StageInput| input.picture.cube || input.env_map.is_some();
    let mut inputs = program.stages.iter().filter_map(|stage| stage.texture.as_ref());
    if inputs.clone().any(reflected) {
        return colour_textures(program).find(|input| !reflected(input)).map(|input| (input, ColourInputs::Reflection));
    }
    let input = colour_textures(program).last()?;
    Some((input, if inputs.all(|other| other == input) { ColourInputs::Constants } else { ColourInputs::Bitmaps }))
}

#[derive(Clone, Copy)]
enum GlowPass {
    Mask,
    KeepAlpha,
    Over { opacity: Option<Opacity>, outer_alpha: u8 },
}

impl GlowPass {
    fn for_state(state: &RenderState, opacity: Option<Opacity>) -> Self {
        if !state.shader_opacity {
            Self::Mask
        } else if state.blending == Some(Blending::Alpha)
            && state.final_blend.is_none_or(|last| last.blending == FrameBufferBlending::AlphaBlend && last.alpha_ref.is_none())
        {
            Self::Over { opacity, outer_alpha: state.color.map_or(255, |color| color[3]) }
        } else {
            Self::KeepAlpha
        }
    }
}

fn additive(blend: FrameBufferBlending) -> bool {
    matches!(blend, FrameBufferBlending::Translucent | FrameBufferBlending::Brighten)
}

fn composed(walk: &Walk, state: &RenderState) -> bool {
    walk.combiner.is_some() || state.static_light_1x.is_some() || state.final_blend.is_some()
}

fn plain_ui(walk: &Walk, state: &RenderState) -> Option<(MaterialId, Option<TileStyle>)> {
    let texture = walk.texture.filter(|_| !composed(walk, state) && state.color.is_none() && state.frame_blend() != FrameBufferBlending::Invisible)?;
    Some((texture, additive(state.frame_blend()).then_some(TileStyle::Translucent)))
}

fn ui_bitmap(ParsedTexture { texture, palette }: &ParsedTexture, style: Option<TileStyle>) -> Option<Image> {
    match style {
        Some(TileStyle::Masked) => texture_to_masked_ui_image(texture, palette.as_deref()),
        _ => texture_to_ui_image(texture, palette.as_deref(), style == Some(TileStyle::Translucent)),
    }
}

impl Game {
    pub fn ui_texture(&mut self, id: PackageId, material: i32) -> Option<(Image, RenderState)> {
        let (walk, state) = self.resolve(id, material);
        Some((self.ui_frame(&walk?, &state)?, state))
    }

    /// A `style` needs a material that is itself a Texture.
    pub fn ui_picture(&mut self, id: PackageId, material: i32, style: Option<TileStyle>) -> Option<(Picture, RenderState)> {
        let (texture, style, wet, state) = if style.is_some() {
            let root = self.export_of(id, material)?;
            if !self.material_class(root)?.is_a(MaterialClass::Texture) {
                return None;
            }
            let (source, state) = self.material_source(id, material)?;
            (source.texture?, style, source.wet, state)
        } else {
            let (walk, state) = self.resolve(id, material);
            let walk = walk?;
            let Some((texture, style)) = plain_ui(&walk, &state) else {
                return Some((Picture::still(self.ui_frame(&walk, &state)?), state));
            };
            (texture, style, walk.wet, state)
        };
        let parsed = self.texture_at(texture.0, texture.1)?;
        let image = ui_bitmap(&parsed, style)?;
        let flipbook = parsed.texture.animation.and_then(|rates| {
            let class = self.material_class(wet.unwrap_or(texture))?;
            if class == MaterialClass::MovieTexture || class.is_a(MaterialClass::FractalTexture) {
                return None;
            }
            self.flipbook(texture, rates, &image, |parsed| ui_bitmap(parsed, style))
        });
        Some((Picture::new(image, flipbook), state))
    }

    fn ui_frame(&mut self, walk: &Walk, state: &RenderState) -> Option<Image> {
        let blend = state.frame_blend();
        if blend == FrameBufferBlending::Invisible {
            return None;
        }
        if let Some(((id, export), style)) = plain_ui(walk, state) {
            return ui_bitmap(self.texture_at(id, export)?.as_ref(), style);
        }
        let coverage = self.reflection_coverage(walk, state);
        let frame = self.colour_frame(walk, state, coverage)?;
        let clamp = frame.clamp();
        let Frame { size: [w, h], mut pixels, .. } = frame;
        let owns_pass = composed(walk, state) || state.color_modifier;
        let cutoff = state.alpha_ref.or((state.blending == Some(Blending::Masked)).then_some(127));
        for pixel in &mut pixels {
            if cutoff.is_some_and(|reference| pixel[3] <= reference) {
                *pixel = [0; 4];
                continue;
            }
            match blend {
                _ if additive(blend) => pixel[3] = 0,
                FrameBufferBlending::Darken => {
                    let [r, g, b, _] = pixel.map(u16::from);
                    *pixel = [0, 0, 0, ((r + g + b + 1) / 3) as u8];
                }
                // This pass adds its colour whole, even where alpha is zero.
                FrameBufferBlending::AlphaModulate => {}
                FrameBufferBlending::Overwrite if owns_pass => pixel[3] = 255,
                _ => premultiply(pixel),
            }
        }
        Some(ui_image(w, h, pixels, clamp))
    }

    pub fn unlit_picture(&mut self, id: PackageId, material: i32) -> Option<UnlitPicture> {
        let (walk, mut state) = self.drawn_walk(id, material, None)?;
        if state.blending == Some(Blending::Invisible) || (walk.cube.is_some() && walk.combiner.is_none()) {
            return None;
        }
        if walk.texture.is_none() && walk.combiner.is_none() {
            state.color.get_or_insert([255; 4]);
        }

        let program = walk.combiner.and_then(|root| self.combiner_program(root));
        let mut bitmap = TextureSource { texture: walk.texture, wet: walk.wet, ..TextureSource::default() };
        let mut recolour = None;
        let mut compose = walk.opacity.is_some();
        if let Some(program) = &program {
            let (input, beside) = flat_colour(program)?;
            bitmap.texture = Some(input.picture.texture);
            bitmap.wet = input.picture.wet;
            let above = &state.uv[..state.combiner_uv.min(state.uv.len())];
            state.uv = UvModifier::inherited(above, input.uv_stream.is_some()).chain(&input.uv).copied().collect();
            state.uv_stream = input.uv_stream.or(state.combiner_uv_stream);
            state.env_map = state.combiner_env_map.filter(|_| input.uv_stream.is_none());
            state.coords_named = state.uv_stream.is_some() || state.env_map.is_some();
            match beside {
                ColourInputs::Constants => recolour = Some(program),
                ColourInputs::Reflection => {}
                ColourInputs::Bitmaps => {
                    let fixed = |input: &StageInput| input.uv.is_empty() && input.picture.wet.is_none();
                    compose |= program.stages.iter().filter_map(|stage| stage.texture.as_ref()).all(fixed);
                }
            }
        }

        let tint = if walk.combiner.is_some() { state.combiner_color } else { state.color };
        let tint = tint.filter(|&color| color != [255; 4]);
        let decode = if recolour.is_some() || tint.is_some() { TextureDecode::Rgba } else { TextureDecode::Keep };
        let direct = walk.combiner.is_none() && walk.glow.is_none() && bitmap.texture.is_some();
        let live = if compose {
            None
        } else if direct {
            Some(self.unbaked_image(bitmap, decode)?)
        } else {
            self.moving_picture(bitmap, decode)
        };
        let frame = if live.is_none() { self.colour_frame(&walk, &state, None) } else { None };
        let (picture, clamp) = if let Some(frame) = frame {
            let clamp = frame.clamp();
            (Picture::still(frame.into_image()), clamp)
        } else {
            let (owner, export) = bitmap.texture?;
            let mut picture = match live {
                Some(picture) => picture,
                None if program.is_none() => self.unbaked_image(bitmap, decode)?,
                None => return None,
            };
            if recolour.is_some() || tint.is_some() {
                picture.map_colours(|color| {
                    let mut color = recolour.map_or(color, |program| program.rgba(|_| color));
                    if let Some(tint) = tint {
                        tint_texel(&mut color, tint);
                    }
                    color
                });
            }
            (picture, self.texture_at(owner, export)?.texture.clamp)
        };
        (state.color, state.combiner_color, state.fade) = (None, None, None);
        Some(UnlitPicture { picture, state, clamp })
    }

    /// `None` for a bitmap that does not change with time.
    fn moving_picture(&mut self, bitmap: TextureSource, decode: TextureDecode) -> Option<Picture> {
        let texture = bitmap.texture?;
        if bitmap.wet.is_none() && self.texture_at(texture.0, texture.1)?.texture.animation.is_none() {
            return self.procedural_picture(texture);
        }
        self.unbaked_image(bitmap, decode).filter(|picture| picture.animation.is_some())
    }

    fn bitmap_frame(&mut self, (id, export): (PackageId, usize)) -> Option<Frame> {
        let parsed = self.texture_at(id, export)?;
        let (w, h, pixels) = p2_assets::mip_rgba(&parsed.texture, 0, parsed.palette.as_deref())?;
        Some(Frame { size: [w, h], pixels, bitmap: Some(parsed) })
    }

    fn reflection_coverage(&mut self, walk: &Walk, state: &RenderState) -> Option<MaterialId> {
        let ((owner, layer), base) = (walk.specular?, walk.texture?);
        let altered = walk.combiner.is_some() || walk.wet.is_some() || walk.switch.is_some() || state.opacity_override.is_some();
        let mapped = state.coords_named || !state.uv.is_empty();
        let kept = layer.mask_is_diffuse && walk.glow.is_none();
        if layer.mask == 0 || state.shader_opacity || altered || kept || mapped || !materials::pass_reads_alpha(state) {
            return None;
        }
        let mask = self.reflection_mask(owner, layer.mask)?;
        let mut own = RenderState::default();
        let shine = self.base_texture_export(owner, layer.material, &mut own, MaterialWalk::ModifiersOnly, None)?;
        if shine.wet.is_some() || shine.switch.is_some() || !own.uv.is_empty() || own.opacity_override.is_some() || own.final_blend.is_some() {
            return None;
        }
        let mut still = |(id, export)| self.reflection_mask(id, export_reference(export)).is_some();
        let drawable = still(base) && match (shine.cube, shine.texture) {
            (Some(cube), _) => self.cube_faces(cube).is_some(),
            (None, texture) => texture.is_some_and(still),
        };
        drawable.then_some(mask)
    }

    fn colour_frame(&mut self, walk: &Walk, state: &RenderState, coverage: Option<MaterialId>) -> Option<Frame> {
        let opacity = walk.opacity.and_then(|(id, input)| self.alpha_source(id, input)).map(|(value, _)| value);
        let (mut frame, tint) = if let Some(root) = walk.combiner {
            (self.combined_frame(root)?, state.combiner_color)
        } else if let Some(texture) = walk.texture {
            let mut frame = self.bitmap_frame(texture)?;
            if let Some(glow) = walk.glow {
                let pass = if coverage == Some(texture) { GlowPass::KeepAlpha } else { GlowPass::for_state(state, opacity) };
                if let Some(pixels) = self.glow_pixels(texture, &frame, glow, pass) {
                    frame.pixels = pixels;
                    if matches!(pass, GlowPass::Over { .. }) {
                        if let Some([r, g, b, _]) = state.color {
                            frame.tint([r, g, b, 255]);
                        }
                        return Some(frame);
                    }
                }
            }
            if let Some(mask) = coverage.filter(|&mask| mask != texture).and_then(|mask| self.bitmap_frame(mask)) {
                replace_alpha(&mut frame.pixels, frame.size.map(|side| side as usize), mask.view());
            }
            (frame, state.color)
        } else {
            let color = state.color?;
            let frame = Frame { size: [1, 1], pixels: vec![[255; 4]], bitmap: None };
            (frame, Some(color))
        };
        if let Some(tint) = tint {
            frame.tint(tint);
        }
        if let Some(alpha) = opacity {
            let outer = state.opacity?.outer_alpha;
            match alpha {
                Opacity::Constant(a) => frame.pixels.iter_mut().for_each(|p| p[3] = a),
                Opacity::Texture(mask) => {
                    let mut mask = self.bitmap_frame(mask)?;
                    if walk.combiner.is_none() && walk.texture.is_none() {
                        let colour = &frame.pixels.first()?[..3];
                        for pixel in &mut mask.pixels {
                            pixel[..3].copy_from_slice(colour);
                        }
                        frame = mask;
                    } else {
                        replace_alpha(&mut frame.pixels, frame.size.map(|x| x as usize), mask.view());
                    }
                }
            }
            if outer != 255 {
                frame.pixels.iter_mut().for_each(|p| p[3] = mul_byte_round(p[3], outer));
            }
        }
        Some(frame)
    }

    fn glow_pixels(
        &mut self,
        base: (PackageId, usize),
        frame: &Frame,
        (owner, layer): (PackageId, GlowLayer),
        pass: GlowPass,
    ) -> Option<Vec<[u8; 4]>> {
        let [diffuse, glow, mask] = [layer.diffuse, layer.material, layer.mask].map(|input| self.unmoved_bitmap(owner, input));
        let (glow, mask) = (glow?, mask?);
        if diffuse? != base {
            return None;
        }
        let opacity_map = match pass {
            GlowPass::Over { opacity: Some(Opacity::Texture(texture)), .. } => Some(texture),
            _ => None,
        };
        let mut others: Vec<((PackageId, usize), Frame)> = Vec::new();
        for input in [glow, mask].into_iter().chain(opacity_map) {
            if input != base && others.iter().all(|(held, _)| *held != input) {
                others.push((input, self.bitmap_frame(input).filter(|other| !other.pixels.is_empty())?));
            }
        }
        let map = |input: (PackageId, usize)| TexelMap::from(others.iter().find(|(held, _)| *held == input).map_or(frame.view(), |(_, other)| other.view()));
        let (glow, mask, opacity_map) = (map(glow), map(mask), opacity_map.map(map));
        let over = frame.size.map(|side| side as usize);
        let blended = frame.pixels.iter().enumerate().map(|(index, &under)| {
            let at = [index % over[0], index / over[0]];
            let (lit, cover) = (sample_nearest(glow, at, over), sample_nearest(mask, at, over)[3]);
            let GlowPass::Over { opacity, outer_alpha } = pass else {
                let [r, g, b] = weighted(under, lit, [u32::from(255 - cover), u32::from(cover)]);
                return [r, g, b, if matches!(pass, GlowPass::Mask) { cover } else { under[3] }];
            };
            let own = match (opacity, opacity_map) {
                (_, Some(map)) => sample_nearest(map, at, over)[3],
                (Some(Opacity::Constant(alpha)), None) => alpha,
                _ => under[3],
            };
            // The contributions are a * (1 - k) and k, for k = mask * a, over 255 cubed until rounding.
            let first = u32::from(mul_byte_round(own, outer_alpha));
            let glowing = u32::from(cover) * first;
            let weights = [first * (255 * 255 - glowing), 255 * glowing];
            let [r, g, b] = weighted(under, lit, weights);
            [r, g, b, ((weights[0] + weights[1] + 255 * 255 / 2) / (255 * 255)) as u8]
        });
        Some(blended.collect())
    }

    fn unmoved_bitmap(&mut self, id: PackageId, material: i32) -> Option<(PackageId, usize)> {
        let mut own = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut own, MaterialWalk::ModifiersOnly, None)?;
        let first_stream = own.plain_coords() && own.uv_stream.is_none_or(|stream| stream == 0);
        let unmoved = own.uv.iter().all(|modifier| matches!(modifier, UvModifier::Panner { .. }));
        walk.texture.filter(|_| first_stream && unmoved)
    }

    fn combined_frame(&mut self, root: (PackageId, usize)) -> Option<Frame> {
        let program = self.combiner_program(root)?;
        let (flat, beside) = flat_colour(&program)?;
        let flat = flat.picture.texture;
        if beside == ColourInputs::Reflection {
            return self.bitmap_frame(flat);
        }
        let mut frames = FxHashMap::default();
        for input in program.stages.iter().filter_map(|s| s.texture.as_ref()) {
            let at = input.picture.texture;
            if let std::collections::hash_map::Entry::Vacant(slot) = frames.entry(at) {
                slot.insert(self.bitmap_frame(at)?);
            }
        }
        let colours = colour_textures(&program).filter_map(|input| frames.get(&input.picture.texture));
        let size = colours.map(|frame| frame.size).max_by_key(|[w, h]| u64::from(*w) * u64::from(*h))?;
        let bitmap = frames.get(&flat)?.bitmap.clone();
        let program = program.try_map(|input| Some(frames.get(&input.picture.texture)?.view()))?;
        Some(Frame { size, pixels: stage_texels(&program, size), bitmap })
    }
}

/// The weights add up to at most 255 cubed, so the sums fit 32 bits.
fn weighted(under: [u8; 4], lit: [u8; 4], [rest, glow]: [u32; 2]) -> [u8; 3] {
    let total = rest + glow;
    if total == 0 {
        return [0; 3];
    }
    std::array::from_fn(|i| ((u32::from(under[i]) * rest + u32::from(lit[i]) * glow + total / 2) / total) as u8)
}
