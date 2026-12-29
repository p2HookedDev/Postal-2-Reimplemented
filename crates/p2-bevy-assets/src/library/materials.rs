use super::*;
use super::combiner::plain_coords;
use crate::texture::texture_combined_with_opacity;
use p2_assets::{OpacityOverride, SurfaceClass};
use p2_package::NAME_CLASS;
use p2_script::{Layouts, StoredValue, read_properties};

const MOST_GROUPS: usize = 8;
const MATERIAL_CLASS: &str = "Engine.Material";
const DEFAULT_MATERIAL: &str = "DefaultMaterial";
const FALLBACK_MATERIAL: &str = "FallbackMaterial";
const LEVEL_INFO: &str = "LevelInfo";
const DEFAULT_TEXTURE: &str = "DefaultTexture";

impl Game {
    pub fn material_texture(&mut self, id: PackageId, material: i32, decode: TextureDecode) -> Option<SectionTexture> {
        let (source, state) = self.material_source(id, material)?;
        self.section_texture(source, state, decode)
    }

    pub fn fluid_texture(&mut self, id: PackageId, material: i32) -> Option<SectionTexture> {
        let walk = self.resolve(id, material).0?;
        let Some((package, export)) = walk.combiner else { return self.material_texture(id, material, TextureDecode::Keep) };
        let combiner = self.combiner_at(package, export)?;
        let sides = [self.resolve(package, combiner.material1), self.resolve(package, combiner.material2)];
        let is_cube = |side: &(Option<Walk>, RenderState)| side.0.as_ref().is_some_and(|walk| walk.cube.is_some());
        let Ok([(cube_side, cube_state), (base, mut base_state)]) = split_by_cube(sides, is_cube) else {
            let tint = self.combiner_tint(package, export);
            let mut texture = self.material_texture(id, material, TextureDecode::Keep)?;
            if tint.is_some() {
                texture.state.color = tint;
            }
            return Some(texture);
        };
        let cube = cube_side?.cube?;
        base_state.color = base_state.color.map(|[r, g, b, _]| [r, g, b, 255]);
        let specular = SpecularSource { image: cube, combine: None, cube: true, env_map: cube_state.env_map, mask: SpecularMask::None, tint: None };
        let base = base.as_ref();
        let source = TextureSource { texture: base.and_then(|base| base.texture), wet: base.and_then(|base| base.wet), specular: Some(specular), darken: base_state.darken, ..TextureSource::default() };
        let mut texture = self.section_texture(source, base_state, TextureDecode::Keep)?;
        if combiner.ops.color == p2_assets::ColorOperation::Multiply
            && let Some((_, params)) = &mut texture.specular
        {
            params.mode = SpecularMode::Multiply;
        }
        Some(texture)
    }

    pub(super) fn combiner_at(&mut self, id: PackageId, export: usize) -> Option<p2_assets::Combiner> {
        self.with_objects(id, |objects, source| read_combiner(objects, source, export).ok())
    }

    fn combiner_tint(&mut self, id: PackageId, export: usize) -> Option<[u8; 4]> {
        let combiner = self.combiner_at(id, export)?;
        if combiner.ops.color != p2_assets::ColorOperation::Multiply {
            return None;
        }
        [combiner.material1, combiner.material2].into_iter().find_map(|side| {
            let (walk, state) = self.resolve(id, side);
            let walk = walk?;
            state.color.filter(|_| walk.texture.is_none() && walk.cube.is_none()).map(|[r, g, b, _]| [r, g, b, 255])
        })
    }

    fn section_texture(&mut self, source: TextureSource, state: RenderState, decode: TextureDecode) -> Option<SectionTexture> {
        let SourceLayers { picture, glow } = self.source_layers(source, decode)?;
        Some(SectionTexture { picture, glow, detail: self.detail_image(source), specular: self.specular_layer(source), state })
    }

    pub fn saved_switch_target(&mut self, id: PackageId, export: usize) -> Option<(PackageId, usize)> {
        let reference = self.with_objects(id, |objects, source| objects.read(source, export).ok()?.object_in("Material", source.package))?;
        self.export_of(id, reference)
    }

    pub fn material_source(&mut self, id: PackageId, material: i32) -> Option<(TextureSource, RenderState)> {
        let drawn = self.drawn_walk(id, material, None)?;
        self.walked_source(id, material, drawn)
    }

    pub fn cleared_switch_source(&mut self, id: PackageId, switch: usize) -> Option<(TextureSource, RenderState)> {
        let material = export_reference(switch);
        let drawn = self.drawn_walk(id, material, Some((id, switch)))?;
        self.walked_source(id, material, drawn)
    }

    fn walked_source(&mut self, id: PackageId, material: i32, (walk, mut state): (Walk, RenderState)) -> Option<(TextureSource, RenderState)> {
        let base_only = walk.switch.is_some() || walk.opacity.is_some() || state.alpha_ref.is_some();
        let mut stages = walk.combiner.filter(|&combiner| !base_only && self.combiner_program(combiner).is_some());
        if walk.cube.is_some() && stages.is_none() {
            return None;
        }
        if walk.opacity.is_some() && walk.combiner.is_none() {
            stages = self.masked_shader(&walk, &state);
            state.combiner_color = state.color.filter(|_| stages.is_some());
        }
        let opacity = walk.opacity.and_then(|(id, reference)| self.alpha_source(id, reference)).map(|(opacity, _)| opacity);
        let combine = walk.combiner.and_then(|(id, export)| self.combine_source(id, export));
        if opacity.is_some() && combine.is_none() && walk.texture.is_none()
            && let Some(layer) = state.opacity
        {
            if let Some(color) = &mut state.color {
                color[3] = layer.outer_alpha;
            }
            if let Some(fade) = &mut state.fade {
                fade.fade.color1[3] = 255;
                fade.fade.color2[3] = 255;
                if let Some(outer) = &mut fade.outer {
                    outer[3] = layer.outer_alpha;
                }
            }
        }
        let plain = combine.is_none() && stages.is_none() && walk.wet.is_none() && walk.texture.is_some() && state.uv.is_empty();
        let glow = walk.glow.filter(|_| plain).and_then(|(id, layer)| Some([self.still_texture(id, layer.material)?, self.still_texture(id, layer.mask)?]));
        let detail = walk.detail.and_then(|(id, reference)| self.resolve(id, reference).0?.texture);
        let specular = walk.specular.and_then(|(id, specular)| self.specular_source(id, specular, plain && glow.is_none()));
        let (specular, specular_uv) = specular.map_or((None, Vec::new()), |(specular, uv)| (Some(specular), uv));
        state.specular_uv = specular_uv;
        let source = TextureSource { texture: walk.texture, opacity, wet: walk.wet, combine, stages, glow, detail, specular, switch: walk.switch, darken: state.darken };
        state.class = self.surface_class(id, material);
        Some((source, state))
    }

    fn masked_shader(&mut self, walk: &Walk, state: &RenderState) -> Option<(PackageId, usize)> {
        let layered = walk.glow.is_some() || walk.detail.is_some() || walk.specular.is_some() || walk.wet.is_some() || state.unlit || state.darken;
        let tested = state.final_blend.is_some_and(|last| last.alpha_ref.is_some());
        let replaced = walk.switch.is_some() || state.opacity_override.is_some();
        if layered || tested || replaced || state.blending != Some(Blending::Alpha) || !plain_coords(state) {
            return None;
        }
        let shader = (walk.opacity?.0, export_index(state.opacity?.shader)?);
        let program = self.combiner_program(shader)?;
        // Precedence between a stream above the shader and another on a branch is unverified.
        let mut inputs = program.stages.iter().filter_map(|stage| stage.texture.as_ref());
        let clash = state.combiner_uv_stream.is_some() && inputs.any(|input| input.uv_stream.is_some());
        (!clash).then_some(shader)
    }

    fn resolve(&mut self, id: PackageId, material: i32) -> (Option<Walk>, RenderState) {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut state, MaterialWalk::Through);
        (walk, state)
    }

    /// `cleared` is a switch whose saved material no longer counts.
    fn drawn_walk(&mut self, id: PackageId, material: i32, cleared: Option<(PackageId, usize)>) -> Option<(Walk, RenderState)> {
        if material == 0 {
            return first_drawn(self.default_material(), |at| self.walk_or_fallback(at, cleared));
        }
        first_drawn(Some((id, material)), |at| self.walk_or_fallback(at, cleared))
            .or_else(|| self.walked_class(id, material).then(|| first_drawn(self.default_material(), |at| self.walk_or_fallback(at, cleared))).flatten())
    }

    fn walked_class(&mut self, id: PackageId, material: i32) -> bool {
        let Some((id, export)) = self.export_of(id, material) else { return false };
        let (package, _) = self.data(id);
        package.exports.get(export).and_then(|export| package.object_name(export.class_index)).is_some_and(p2_assets::walked_material_class)
    }

    fn walk_or_fallback(&mut self, (id, material): (PackageId, i32), cleared: Option<(PackageId, usize)>) -> Result<(Walk, RenderState), Option<(PackageId, i32)>> {
        match self.resolve(id, material) {
            (Some(walk), state) if cleared.is_none() || walk.switch != cleared => Ok((walk, state)),
            _ => Err(self.fallback_material(id, material)),
        }
    }

    pub fn fallback_material(&mut self, id: PackageId, material: i32) -> Option<(PackageId, i32)> {
        let (id, export) = self.export_of(id, material)?;
        let fallback = self.with_objects(id, |objects, source| objects.read(source, export).ok()?.object_in(FALLBACK_MATERIAL, source.package))?;
        Some((id, fallback))
    }

    fn default_material(&mut self) -> Option<(PackageId, i32)> {
        let (id, class) = self.export_by_path_of_class(MATERIAL_CLASS, NAME_CLASS)?;
        let (package, data) = self.data(id);
        let layout = Layouts::new(&self.loader).layout(Source { package, data }, class).ok()?;
        let mut reader = package.export_reader(data, &package.exports[class]).ok()?;
        reader.seek(layout.defaults_offset?).ok()?;
        let defaults = read_properties(package, &mut reader, &layout).ok()?;
        defaults.values.iter().find(|value| value.array_index == 0 && value.name.eq_ignore_ascii_case(DEFAULT_MATERIAL)).and_then(|value| match value.value {
            StoredValue::Object(reference) if reference != 0 => Some((id, reference)),
            _ => None,
        })
    }

    pub fn level_default_texture(&mut self, map: PackageId) -> Option<(PackageId, i32)> {
        let (package, _) = self.data(map);
        let level = package.exports.iter().position(|export| package.object_name(export.class_index) == Some(LEVEL_INFO))?;
        let class_index = package.exports[level].class_index;
        let (class_id, _) = self.export_of(map, class_index)?;
        let class_package: *const Package = self.data(class_id).0;
        self.with_objects(map, |objects, source| {
            let (found, reference) = objects.read(source, level).ok()?.object(DEFAULT_TEXTURE)?;
            if std::ptr::eq(found, source.package) {
                Some((map, reference))
            } else if std::ptr::eq(found, class_package) {
                Some((class_id, reference))
            } else {
                None
            }
        })
    }

    fn alpha_source(&mut self, id: PackageId, material: i32) -> Option<(Opacity, RenderState)> {
        let (walk, state) = self.resolve(id, material);
        let alpha = match walk?.texture {
            Some(texture) => Opacity::Texture(texture),
            None => Opacity::Constant(state.color.map_or(255, |color| color[3])),
        };
        Some((alpha, state))
    }

    fn surface_class(&mut self, id: PackageId, material: i32) -> SurfaceClass {
        let Some((package, export)) = self.export_of(id, material) else { return SurfaceClass::Default };
        let pkg = self.data(package).0;
        let mut names = vec![self.package_name(package)];
        let mut at = Some(export);
        while names.len() <= MOST_GROUPS
            && let Some(found) = at.and_then(|index| pkg.exports.get(index))
        {
            names.push(pkg.name(found.object_name));
            at = export_index(found.package_index);
        }
        SurfaceClass::of(&names)
    }

    fn specular_source(&mut self, id: PackageId, p2_assets::SpecularLayer { material: specular, mask, mask_is_diffuse: diffuse_mask }: p2_assets::SpecularLayer, bake: bool) -> Option<(SpecularSource, Vec<UvModifier>)> {
        let (walk, state) = self.resolve(id, specular);
        let walk = walk?;
        let (image, cube) = match (walk.cube, walk.texture) {
            (Some(cube), _) => (cube, true),
            (None, Some(texture)) => (texture, false),
            _ => return None,
        };
        let mask = match mask {
            0 => SpecularMask::None,
            _ if diffuse_mask => SpecularMask::BaseAlpha,
            _ => match self.alpha_source(id, mask)? {
                (Opacity::Texture(texture), mask_state) if bake && mask_state.uv.is_empty() => SpecularMask::Texture(texture),
                (Opacity::Texture(_), _) => return None,
                (Opacity::Constant(alpha), _) => SpecularMask::Constant(alpha),
            },
        };
        let uv = if cube { Vec::new() } else { state.uv };
        let combine = walk.combiner.filter(|_| !cube).and_then(|(id, export)| self.combine_source(id, export));
        let tint = walk.combiner.filter(|_| cube).and_then(|(id, export)| self.combiner_tint(id, export));
        Some((SpecularSource { image, combine, cube, env_map: state.env_map, mask, tint }, uv))
    }

    pub fn specular_layer(&mut self, source: TextureSource) -> Option<(Picture, SpecularParams)> {
        let specular = source.specular?;
        Some((self.specular_image(specular)?, specular_params(source)?))
    }

    pub fn specular_image(&mut self, specular: SpecularSource) -> Option<Picture> {
        let (id, export) = specular.image;
        Some(Picture::still(if specular.cube {
            let faces = self.with_objects(id, |objects, source| read_cubemap_faces(objects, source, export).ok())?;
            let mut decoded = Vec::new();
            for face in faces {
                let face = self.export_of(id, face)?;
                let mut face = self.rgba_at(face)?;
                if let Some(tint) = specular.tint {
                    tint_texels(&mut face.2, tint);
                }
                decoded.push(face);
            }
            cube_image(std::array::from_fn(|face| view(&decoded[face])))
        } else if let Some(image) = specular.combine.and_then(|combine| self.combined_image(combine, None)) {
            image
        } else {
            return self.bitmap_picture((id, export), TextureDecode::Keep);
        }))
    }

    pub fn detail_image(&mut self, source: TextureSource) -> Option<Picture> {
        self.bitmap_picture(source.detail?, TextureDecode::Keep)
    }

    pub(super) fn bitmap_picture(&mut self, texture: (PackageId, usize), decode: TextureDecode) -> Option<Picture> {
        if let Some(procedural) = self.procedural_picture(texture) {
            return Some(procedural);
        }
        let (image, animation) = self.decoded_image(texture, decode)?;
        let flipbook = animation.and_then(|first| self.flipbook(texture, first, &image, decode));
        Some(Picture::new(image, flipbook))
    }

    fn decoded_image(&mut self, (id, export): (PackageId, usize), decode: TextureDecode) -> Option<(Image, Option<TextureAnimation>)> {
        let parsed = self.texture_at(id, export)?;
        Some((texture_image(&parsed.texture, parsed.palette.as_deref(), decode)?, parsed.texture.animation))
    }

    fn flipbook(&mut self, head: (PackageId, usize), rates: TextureAnimation, first: &Image, decode: TextureDecode) -> Option<Flipbook> {
        let mut frames = vec![first.data.clone()?];
        let mut seen = vec![head];
        let (mut at, mut next) = (head, Some(rates.next));
        while let Some(reference) = next {
            at = self.export_of(at.0, reference)?;
            if seen.contains(&at) {
                break;
            }
            let (image, animation) = self.decoded_image(at, decode)?;
            let frame = image.data?;
            if frame.len() != frames[0].len() || image.texture_descriptor.format != first.texture_descriptor.format {
                return None;
            }
            frames.push(frame);
            seen.push(at);
            next = animation.map(|animation| animation.next);
        }
        let clock = FlipbookClock::new(frames.len(), rates.min_frame_rate, rates.max_frame_rate);
        (frames.len() > 1).then_some(Flipbook { frames, clock })
    }

    fn alpha_glow(&mut self, source: TextureSource) -> Option<Image> {
        source.opacity?;
        let (id, export) = match source.specular?.mask {
            SpecularMask::BaseAlpha => source.texture?,
            SpecularMask::Texture(texture) => texture,
            SpecularMask::None | SpecularMask::Constant(_) => return None,
        };
        let parsed = self.texture_at(id, export)?;
        alpha_on_color_image(&parsed.texture, parsed.palette.as_deref(), [0; 3])
    }

    fn glow_bake(&mut self, source: TextureSource) -> Option<(Image, Image)> {
        let [glow, mask] = source.glow?;
        let (diffuse, glow, mask) = (self.rgba_at(source.texture?)?, self.rgba_at(glow)?, self.rgba_at(mask)?);
        Some(texture_glow(view(&diffuse), view(&glow), view(&mask)))
    }

    fn combine_source(&mut self, id: PackageId, export: usize) -> Option<CombineSource> {
        let combiner = self.combiner_at(id, export)?;
        let material1 = self.still_texture(id, combiner.material1)?;
        let material2 = self.still_texture(id, combiner.material2)?;
        let mask = match combiner.mask {
            0 => None,
            mask => Some(self.still_texture(id, mask)?),
        };
        Some(CombineSource { ops: combiner.ops, material1, material2, mask })
    }

    pub fn combined_source(
        &mut self,
        [material1, material2]: [(PackageId, usize); 2],
        mask: Option<(PackageId, usize)>,
        ops: CombineOps,
    ) -> Option<(TextureSource, RenderState)> {
        let (walk, state) = self.resolve(material1.0, export_reference(material1.1));
        let texture = walk?.texture.filter(|_| state.uv.is_empty())?;
        let material2 = self.still_texture(material2.0, export_reference(material2.1))?;
        let mask = match mask {
            Some((id, export)) => Some(self.still_texture(id, export_reference(export))?),
            None => None,
        };
        let combine = CombineSource { ops, material1: texture, material2, mask };
        Some((TextureSource { texture: Some(texture), combine: Some(combine), ..TextureSource::default() }, state))
    }

    fn still_texture(&mut self, id: PackageId, material: i32) -> Option<(PackageId, usize)> {
        let (walk, state) = self.resolve(id, material);
        walk?.texture.filter(|_| state.uv.is_empty())
    }

    fn combined_image(&mut self, combine: CombineSource, opacity: Option<Opacity>) -> Option<Image> {
        let (material1, material2) = (self.rgba_at(combine.material1)?, self.rgba_at(combine.material2)?);
        let mask = match combine.mask {
            Some(mask) => Some(self.rgba_at(mask)?),
            None => None,
        };
        let opacity = match opacity {
            Some(Opacity::Texture(texture)) => self.rgba_at(texture),
            Some(Opacity::Constant(alpha)) => Some((1, 1, vec![[alpha; 4]])),
            None => None,
        };
        let (material1, material2, mask) = (view(&material1), view(&material2), mask.as_ref().map(view));
        Some(match opacity {
            Some(opacity) => texture_combined_with_opacity(combine.ops, material1, material2, mask, view(&opacity)),
            None => texture_combined(&combine.ops, material1, material2, mask),
        })
    }

    pub fn wet_source(&mut self, source: TextureSource) -> Option<WetSource> {
        let (wet_id, wet_export) = source.wet?;
        let (texture_id, texture_export) = source.texture?;
        let params = self.with_objects(wet_id, |objects, source| read_wet_params(objects, source, wet_export).ok())?;
        let size = self.texture_at(wet_id, wet_export).and_then(|wet| wet.texture.mips.first().map(|mip| (mip.width, mip.height)));
        let parsed = self.texture_at(texture_id, texture_export)?;
        let palette = parsed.palette.as_ref().filter(|_| parsed.texture.format == TextureFormat::P8)?.clone();
        let mip = parsed.texture.mips.first()?;
        let (width, height) = size.unwrap_or((mip.width, mip.height));
        let sim = WetSim::new(&params, width, height, mip)?;
        let mips = vec![Mip { width, height, data: sim.indices().to_vec() }];
        Some(WetSource { sim, texture: Texture { mips, ..parsed.texture.clone() }, palette, clock: WetClock::default() })
    }

    pub fn source_layers(&mut self, source: TextureSource, decode: TextureDecode) -> Option<SourceLayers> {
        let decode = if source.darken { TextureDecode::Rgba } else { decode };
        let (baked, glow) = self.glow_bake(source).unzip();
        let mut picture = match baked.filter(|_| source.opacity.is_none()) {
            Some(image) => Picture::new(image, self.wet_source(source)),
            None => self.unbaked_image(source, decode)?,
        };
        if source.darken {
            picture.invert_color();
        }
        let glow = glow.or_else(|| self.alpha_glow(source));
        Some(SourceLayers { picture, glow })
    }

    fn unbaked_image(&mut self, source: TextureSource, decode: TextureDecode) -> Option<Picture> {
        let wet = if source.opacity.is_none() { self.wet_source(source) } else { None };
        if let Some(combine) = source.combine
            && let Some(image) = self.combined_image(combine, source.opacity)
        {
            return Some(Picture::new(image, wet));
        }
        if let Some(wet) = wet {
            return wet_picture(wet);
        }
        let Some(base) = source.texture else {
            let image = match source.opacity {
                Some(Opacity::Texture((id, export))) => {
                    let parsed = self.texture_at(id, export)?;
                    alpha_on_color_image(&parsed.texture, parsed.palette.as_deref(), [255; 3])?
                }
                Some(Opacity::Constant(alpha)) => white_image(alpha),
                None => white_image(255),
            };
            return Some(Picture::still(image));
        };
        let mask = match (source.opacity, source.specular) {
            (Some(Opacity::Constant(alpha)), _) => {
                let parsed = self.texture_at(base.0, base.1)?;
                return texture_with_constant_alpha(&parsed.texture, parsed.palette.as_deref(), alpha).map(Picture::still);
            }
            (Some(Opacity::Texture(texture)), _) | (None, Some(SpecularSource { mask: SpecularMask::Texture(texture), .. })) => Some(texture),
            (None, _) => None,
        };
        if let Some(mask) = mask.and_then(|(id, export)| self.texture_at(id, export)) {
            let parsed = self.texture_at(base.0, base.1)?;
            if let Some(image) = texture_with_opacity(&parsed.texture, parsed.palette.as_deref(), &mask.texture, mask.palette.as_deref()) {
                return Some(Picture::still(image));
            }
        }
        self.bitmap_picture(base, decode)
    }

    pub fn ui_texture(&mut self, id: PackageId, material: i32) -> Option<(Image, RenderState)> {
        let (walk, state) = self.resolve(id, material);
        let (id, export) = walk?.texture?;
        let parsed = self.texture_at(id, export)?;
        Some((texture_to_ui_image(&parsed.texture, parsed.palette.as_deref(), state.blending == Some(Blending::Additive))?, state))
    }

    pub fn texture(&mut self, id: PackageId, reference: i32) -> Option<Arc<ParsedTexture>> {
        let (id, export) = self.export_of(id, reference)?;
        self.texture_at(id, export)
    }

    pub(super) fn texture_at(&mut self, id: PackageId, export: usize) -> Option<Arc<ParsedTexture>> {
        if let Some(parsed) = self.textures.get(&(id, export)) {
            return Some(Arc::clone(parsed));
        }
        if let Some(parsed) = self.resident.get(&(id, export)) {
            Arc::make_mut(&mut self.textures).insert((id, export), Arc::clone(parsed));
            return Some(Arc::clone(parsed));
        }
        let texture = self.with_objects(id, |objects, source| read_texture(objects, source, export).ok())?;
        let palette = match texture.palette {
            Some(reference) => {
                let (palette_id, palette_export) = self.export_of(id, reference)?;
                let (pkg, file) = self.data(palette_id);
                read_palette(pkg, file, &pkg.exports[palette_export]).ok()
            }
            None => None,
        };
        let parsed = Arc::new(ParsedTexture { texture, palette });
        Arc::make_mut(&mut self.textures).insert((id, export), Arc::clone(&parsed));
        Some(parsed)
    }

    fn rgba_at(&mut self, (id, export): (PackageId, usize)) -> Option<(u32, u32, Vec<[u8; 4]>)> {
        let parsed = self.texture_at(id, export)?;
        p2_assets::mip_rgba(&parsed.texture, 0, parsed.palette.as_deref())
    }

    pub(super) fn base_texture_export(
        &mut self,
        mut id: PackageId,
        mut material: i32,
        state: &mut RenderState,
        mode: MaterialWalk,
    ) -> Option<Walk> {
        let (mut opacity, mut opacity_owner) = (None, id);
        let mut wet = None;
        let mut combiner = None;
        let mut glow = None;
        let mut detail = None;
        let mut specular = None;
        let mut switch = None;
        for _ in 0..MAX_HOPS {
            let found = self.with_objects(id, |objects, source| base_texture(objects, source, material, &mut *state, mode)).ok()?;
            let export = |reference: Option<i32>| reference.and_then(export_index).map(|export| (id, export));
            match state.opacity_override {
                Some(OpacityOverride { material, outer: true, diffuse, .. }) => {
                    if let Some(diffuse) = diffuse.filter(|_| opacity.is_none() && state.opacity.is_some())
                        && let Some(diffuse) = self.export_of(id, diffuse)
                        && self.export_of(opacity_owner, material) == Some(diffuse)
                    {
                        state.opacity = None;
                    }
                }
                _ => opacity_owner = id,
            }
            opacity = opacity.or(state.opacity.map(|layer| (opacity_owner, layer.material)));
            wet = wet.or(export(state.wet));
            combiner = combiner.or(export(state.combiner));
            glow = glow.or(state.glow.map(|references| (id, references)));
            detail = detail.or(state.detail.map(|detail| (id, detail.material)));
            specular = specular.or(state.specular.map(|references| (id, references)));
            switch = switch.or(export(state.switch));
            let walk = |texture, cube, stop| Some(Walk { texture, opacity, wet, combiner, glow, detail, specular, cube, switch, stop });
            match found {
                BaseTexture::Texture(export) => return walk(Some((id, export_index(export)?)), None, None),
                BaseTexture::Color => return walk(None, None, None),
                BaseTexture::Cubemap(export) => return walk(None, Some((id, export_index(export)?)), None),
                BaseTexture::Stop(kind, export) => return walk(None, None, Some((id, export_index(export)?, kind))),
                BaseTexture::None if state.blending == Some(Blending::Invisible) => return walk(None, None, None),
                BaseTexture::None => return None,
                BaseTexture::Import(import) => {
                    if let Some(held) = &mut state.opacity_override {
                        held.outer = true;
                    }
                    (id, material) = self.export_of(id, import).map(|(id, e)| (id, export_reference(e)))?;
                }
            }
        }
        None
    }
}

pub(super) fn wet_picture(wet: WetSource) -> Option<Picture> {
    Some(Picture::new(texture_image(&wet.texture, Some(wet.palette.as_slice()), TextureDecode::Rgba)?, Some(wet)))
}

fn first_drawn<M, W>(start: Option<M>, mut step: impl FnMut(M) -> Result<W, Option<M>>) -> Option<W> {
    let mut at = start;
    for _ in 0..MAX_HOPS {
        match step(at?) {
            Ok(walk) => return Some(walk),
            Err(next) => at = next,
        }
    }
    None
}

fn split_by_cube<T>([a, b]: [T; 2], is_cube: impl Fn(&T) -> bool) -> Result<[T; 2], [T; 2]> {
    if is_cube(&a) {
        Ok([a, b])
    } else if is_cube(&b) {
        Ok([b, a])
    } else {
        Err([a, b])
    }
}

fn tint_texels(texels: &mut [[u8; 4]], tint: [u8; 4]) {
    for texel in texels {
        for (c, t) in texel[..3].iter_mut().zip(tint) {
            *c = p2_math::mul_byte_round(*c, t);
        }
    }
}

fn white_image(alpha: u8) -> Image {
    use wgpu_types::{Extent3d, TextureDimension, TextureFormat};
    let size = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
    Image::new_fill(size, TextureDimension::D2, &[255, 255, 255, alpha], TextureFormat::Rgba8UnormSrgb, bevy::asset::RenderAssetUsages::RENDER_WORLD)
}

fn view((width, height, texels): &(u32, u32, Vec<[u8; 4]>)) -> (u32, u32, &[[u8; 4]]) {
    (*width, *height, texels.as_slice())
}


#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-assets/library/materials.rs"]
mod tests;
