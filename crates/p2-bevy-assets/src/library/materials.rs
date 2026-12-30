use super::*;
use p2_assets::combiner::Input;
use p2_assets::{FrameBufferBlending, GlowMask, MaterialClass, MaterialSize, OpacityOverride, StopKind, SurfaceClass, SwitchTrace, read_material_size};
use p2_package::NAME_CLASS;
use p2_script::{Layouts, StoredValue, read_properties};
use rustc_hash::FxHashSet;
use std::collections::hash_map::Entry;

const MOST_GROUPS: usize = 8;
const MATERIAL_CLASS: &str = "Engine.Material";
const DEFAULT_MATERIAL: &str = "DefaultMaterial";
const FALLBACK_MATERIAL: &str = "FallbackMaterial";
const LEVEL_INFO: &str = "LevelInfo";
const DEFAULT_TEXTURE: &str = "DefaultTexture";

pub(super) struct CubeFaces {
    faces: Vec<Arc<ParsedTexture>>,
    edge: u32,
    levels: usize,
}

pub(super) fn pass_reads_alpha(state: &RenderState) -> bool {
    state.alpha_ref.is_some() || matches!(state.frame_blend(), FrameBufferBlending::AlphaBlend | FrameBufferBlending::AlphaModulate)
}

impl Game {
    pub fn material_texture(&mut self, id: PackageId, material: i32, decode: TextureDecode) -> Option<SectionTexture> {
        let (source, state) = self.material_source(id, material)?;
        if source.cube_base {
            return None;
        }
        self.section_texture(source, state, decode)
    }

    /// `None` when no bitmap below it gives both sides.
    pub fn material_size(&mut self, id: PackageId, material: i32) -> Option<[u32; 2]> {
        let (mut left, mut seen, mut size) = (vec![(id, material)], FxHashSet::default(), [0; 2]);
        while let Some((id, reference)) = left.pop() {
            let Some(found @ (id, export)) = self.export_of(id, reference) else { continue };
            if !seen.insert(found) {
                continue;
            }
            match self.with_objects(id, |objects, source| read_material_size(objects, source, export)) {
                Ok(MaterialSize::Bitmap(bitmap)) => size = std::array::from_fn(|axis| bitmap[axis].max(size[axis])),
                Ok(MaterialSize::Inputs(inputs)) => left.extend(inputs.into_iter().filter(|&input| input != 0).map(|input| (id, input))),
                Err(_) => {}
            }
        }
        (!size.contains(&0)).then_some(size)
    }

    pub(super) fn combiner_at(&mut self, id: PackageId, export: usize) -> Option<p2_assets::Combiner> {
        self.with_objects(id, |objects, source| read_combiner(objects, source, export).ok())
    }

    fn section_texture(&mut self, source: TextureSource, state: RenderState, decode: TextureDecode) -> Option<SectionTexture> {
        let SourceLayers { picture, glow } = self.source_layers(source, decode)?;
        Some(SectionTexture { picture, glow, detail: self.detail_image(source), specular: self.specular_layer(source), state })
    }

    pub fn with_material_choices<T>(&mut self, selected: &mut MaterialChoices, draw: impl FnOnce(&mut Self) -> T) -> (T, SwitchReads) {
        let outer = self.switches.reads.replace(SwitchReads::default());
        std::mem::swap(&mut self.switches.selected, selected);
        let result = draw(self);
        std::mem::swap(&mut self.switches.selected, selected);
        let reads = std::mem::replace(&mut self.switches.reads, outer).unwrap_or_default();
        (result, reads)
    }

    fn switch_input(&mut self, switch: MaterialId) -> Option<MaterialId> {
        let input = self.switches.selected.get(&switch).copied().unwrap_or_else(|| self.saved_switch_target(switch.0, switch.1));
        self.switches.visits = self.switches.visits.wrapping_add(1);
        if let Some(reads) = &mut self.switches.reads && !reads.inputs.iter().any(|&(at, _)| at == switch) {
            reads.inputs.push((switch, input));
        }
        input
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

    pub(super) fn untracked_switch(&self, walk: &Walk) -> bool {
        walk.switch.is_some() && self.switches.reads.is_none()
    }

    fn walked_source(&mut self, id: PackageId, material: i32, (walk, mut state): (Walk, RenderState)) -> Option<(TextureSource, RenderState)> {
        let whole = !self.untracked_switch(&walk) || self.export_of(id, material) == walk.switch;
        let combine = walk.combiner.and_then(|(id, export)| self.combine_source(id, export));
        let (stages, stage_glow) = if walk.opacity.is_some() {
            let masked = if combine.is_none() || walk.glow.is_some() { self.masked_shader(&walk, &state) } else { None };
            let (shader, glow) = masked.unzip();
            if walk.combiner.is_none() {
                state.combiner_color = state.color.filter(|_| shader.is_some());
            }
            (shader, glow.flatten())
        } else if walk.combiner.is_none() && state.env_map.is_some() && whole && walk.cube.is_some() {
            if state.blending == Some(Blending::Masked) {
                return None;
            }
            state.begin_stages();
            (walk.cube, None)
        } else {
            let stages = walk.combiner.filter(|&combiner| whole && self.combiner_program(combiner).is_some());
            (stages, None)
        };
        if walk.cube.is_some() && stages.is_none() {
            return None;
        }
        let opacity = walk.opacity.and_then(|(id, reference)| self.alpha_source(id, reference)).map(|(opacity, _)| opacity);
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
        let tested = walk.combiner.is_some() && state.final_blend.is_some_and(|pass| pass.alpha_ref.is_some());
        let plain = combine.is_none() && (stages.is_none() || tested) && walk.wet.is_none() && walk.texture.is_some() && state.uv.is_empty();
        let own_opacity = state.shader_opacity && walk.opacity.is_none() && walk.combiner.is_none() && walk.texture.is_some();
        let second_pass = own_opacity && state.frame_blend() == FrameBufferBlending::AlphaBlend;
        let shared_alpha = own_opacity && pass_reads_alpha(&state);
        let reuse = if second_pass {
            Some(GlowMask::BaseAlpha)
        } else if plain && whole && state.blending == Some(Blending::Opaque) && !state.shader_opacity
            && walk.opacity.is_none() && state.opacity_override.is_none() && state.alpha_ref.is_none() && state.final_blend.is_none()
        {
            Some(GlowMask::TextureAlpha)
        } else {
            None
        };
        let glow = stage_glow.or_else(|| self.bitmap_glow(&walk, &mut state, plain, reuse));
        let detail = walk.detail.and_then(|(id, reference)| self.resolve(id, reference).0?.texture);
        let mask_image = (shared_alpha && state.uv.is_empty())
            || (stages.is_some() && (opacity.is_some() || self.reflection_over_stages(&walk, &state)));
        let baked = matches!(glow, Some(GlowSource::Baked(_)));
        let reflection = if baked { self.reflection_over_glow(&walk, &state) } else { None };
        let bake = match glow {
            None => plain || mask_image,
            Some(GlowSource::DiffuseMask(_)) => walk.specular.is_some_and(|(owner, layer)| {
                self.reflection_mask(owner, layer.mask).is_some() && walk.texture.is_some_and(|base| self.unchanging(base))
            }),
            _ => reflection.is_some(),
        };
        // With a distinct opacity the glow image has room for one mask, and a baked glow already fills it.
        let masks_clash = walk.opacity.is_some() && baked;
        let layer = walk.specular.filter(|(_, specular)| !(masks_clash && specular.mask_is_diffuse));
        // Stages read the first UV set as the mesh holds it, so nothing above the base may move or replace it.
        let staged = plain && walk.combiner.is_none() && !state.coords_named;
        let specular = layer.and_then(|(id, specular)| self.specular_source(id, specular, &state.uv[..specular.outer_uv], bake, staged));
        let (mut specular, specular_uv) = specular.map_or((None, Vec::new()), |(specular, uv)| (Some(specular), uv));
        if let (Some(specular), Some(mask)) = (&mut specular, reflection) {
            specular.mask = SpecularMask::Texture(mask);
        }
        state.specular_uv = specular_uv;
        let flat_mask = specular.is_some_and(|layer| matches!(layer.mask, SpecularMask::Texture(_)));
        let stages = stages.filter(|_| !(tested && plain && (baked || flat_mask)));
        let keep_base_alpha = match specular.map(|layer| layer.mask) {
            Some(SpecularMask::Texture(mask)) => shared_alpha || (plain && glow.is_none() && walk.opacity.is_none()
                && walk.texture.is_some_and(|base| !self.can_share_alpha(base, mask))),
            _ => second_pass && glow.is_some(),
        };
        // One draw runs one program, so a staged reflection leaves no room for the coverage.
        let coverage = keep_base_alpha && staged && pass_reads_alpha(&state) && !state.shader_opacity
            && specular.is_some_and(|layer| layer.stages.is_none())
            && walk.specular.and_then(|(owner, layer)| self.bare_bitmap(owner, layer.mask)).is_some_and(|mask| walk.texture != Some(mask));
        let base_picture = if coverage {
            state.begin_stages();
            BasePicture::Coverage
        } else if keep_base_alpha {
            BasePicture::Original
        } else if shared_alpha && baked {
            BasePicture::GlowOverOpacity
        } else {
            BasePicture::LastMask
        };
        let switch = walk.switch.or_else(|| self.switches.reads.as_ref()?.inputs.first().map(|&(input, _)| input));
        if let Some((_, export)) = switch {
            state.switch.get_or_insert(export_reference(export));
        }
        let source = TextureSource {
            texture: walk.texture, opacity, base_picture, wet: walk.wet, combine, stages,
            cube_base: walk.cube.is_some(), glow, detail, specular, switch,
        };
        state.class = self.surface_class(id, material);
        Some((source, state))
    }

    fn reflection_over_stages(&mut self, walk: &Walk, state: &RenderState) -> bool {
        let (Some(color), Some((owner, specular))) = (walk.combiner, walk.specular) else { return false };
        if state.blending != Some(Blending::Opaque) || walk.opacity.is_some() || walk.glow.is_some() || specular.mask_is_diffuse {
            return false;
        }
        // The reflection mask reads plain mesh UVs. Only transforms inside a colour input stay on that input.
        if state.combiner_uv != 0 || state.combiner_uv_stream.is_some() || state.combiner_env_map.is_some() || self.reflection_mask(owner, specular.mask).is_none() {
            return false;
        }
        self.combiner_program(color).is_some_and(|program| {
            program.stages.iter().filter_map(|stage| stage.texture.as_ref()).all(|slot| slot.uv_stream.unwrap_or(0) == 0)
        })
    }

    fn masked_shader(&mut self, walk: &Walk, state: &RenderState) -> Option<((PackageId, usize), Option<GlowSource>)> {
        let layer = state.opacity?;
        let layered = walk.detail.is_some() || state.darken;
        let unsupported_mask = walk.specular.is_some_and(|(owner, spec)| {
            if walk.combiner.is_some() || spec.mask == 0 {
                return spec.mask_is_diffuse || !state.uv.is_empty() || walk.wet.is_some();
            }
            state.combiner_uv != 0 || spec.mask_is_diffuse || self.reflection_mask(owner, spec.mask).is_none()
        });
        let tested = state.final_blend.is_some_and(|last| last.alpha_ref.is_some());
        let replaced = self.untracked_switch(walk) || state.opacity_override.is_some();
        if layered || unsupported_mask || tested || replaced || state.blending != Some(Blending::Alpha) || !layer.plain_coords {
            return None;
        }
        let shader = (walk.opacity?.0, export_index(layer.shader)?);
        let glow = match walk.glow {
            Some(_) => Some(GlowSource::StageMask(self.stage_glow_mask(walk, state)?)),
            None => None,
        };
        let program = self.combiner_program(shader)?;
        // Precedence between a stream above the shader and another on a branch is unverified.
        let named = program.stages.iter().filter_map(|stage| stage.texture.as_ref()).any(|input| input.uv_stream.is_some());
        let shared_coords = walk.specular.is_some() || glow.is_some();
        let clash = state.combiner_uv_stream.is_some() && named || shared_coords && (named || state.combiner_uv_stream.is_some());
        (!clash).then_some((shader, glow))
    }

    fn stage_glow_mask(&mut self, walk: &Walk, state: &RenderState) -> Option<(PackageId, usize)> {
        let ((id, glow), layer) = (walk.glow?, state.opacity?);
        let modified = state.final_blend.is_some() || state.combiner_uv != 0 || state.combiner_color.is_some();
        if modified || walk.combiner.is_none() || walk.specular.is_some() || id != walk.opacity?.0 || glow.material != layer.color_input {
            return None;
        }
        let (mask, opacity) = (self.bare_bitmap(id, glow.mask)?, self.bare_bitmap(id, layer.material)?);
        (mask != opacity && self.unchanging(mask)).then_some(mask)
    }

    fn bitmap_glow(&mut self, walk: &Walk, state: &mut RenderState, plain: bool, reuse: Option<GlowMask>) -> Option<GlowSource> {
        let (owner, layer) = walk.glow?;
        if let Some(mask) = reuse && layer.material == layer.diffuse && self.bare_bitmap(owner, layer.diffuse) == walk.texture {
            match mask {
                GlowMask::BaseAlpha if layer.mask == layer.diffuse => {
                    state.glow_from_base = Some(mask);
                    return None;
                }
                GlowMask::TextureAlpha => {
                    if let Some(bitmap) = self.bare_bitmap(owner, layer.mask) {
                        state.glow_from_base = Some(mask);
                        return Some(GlowSource::DiffuseMask(bitmap));
                    }
                }
                GlowMask::BaseAlpha => {}
            }
        }
        if !plain {
            return None;
        }
        if let (Some(color), Some(mask)) = (self.still_texture(owner, layer.material, None), self.still_texture(owner, layer.mask, None)) {
            return Some(GlowSource::Baked([color, mask]));
        }
        let (moving, uv) = self.moving_glow(walk, state)?;
        state.glow_uv = uv;
        Some(moving)
    }

    fn moving_glow(&mut self, walk: &Walk, state: &RenderState) -> Option<(GlowSource, Vec<UvModifier>)> {
        let ((owner, layer), base) = (walk.glow?, walk.texture?);
        let extra = walk.specular.is_some() || walk.combiner.is_some() || self.untracked_switch(walk) || state.opacity_override.is_some();
        let plain = state.blending == Some(Blending::Opaque) && state.final_blend.is_none() && !state.color_modifier && !state.coords_named;
        if extra || !plain || self.bare_bitmap(owner, layer.diffuse)? != base {
            return None;
        }
        let mask = self.bare_bitmap(owner, layer.mask)?;
        if !self.unchanging(base) || (base != mask && !self.unchanging(mask)) {
            return None;
        }
        let mut own = RenderState::default();
        let glow = self.base_texture_export(owner, layer.material, &mut own, MaterialWalk::ModifiersOnly, None)?;
        let color = glow.texture?;
        let altered = glow.wet.is_some() || self.untracked_switch(&glow) || own.opacity_override.is_some() || own.final_blend.is_some() || own.color.is_some();
        let other_coords = own.uv.is_empty() || !own.plain_coords() || own.uv_stream.is_some_and(|stream| stream != 0);
        (!altered && !other_coords && self.unchanging(color)).then_some((GlowSource::Moving { color, mask }, own.uv))
    }

    fn reflection_over_glow(&mut self, walk: &Walk, state: &RenderState) -> Option<(PackageId, usize)> {
        let ((owner, glow), (holder, specular)) = (walk.glow?, walk.specular?);
        let replaced = self.untracked_switch(walk) || walk.wet.is_some() || state.shader_opacity || state.opacity_override.is_some();
        let tinted = state.color_modifier || state.color_blend || state.color.is_some();
        let invisible = state.frame_blend() == FrameBufferBlending::Invisible;
        if replaced || tinted || invisible || state.coords_named || !state.uv.is_empty() {
            return None;
        }
        let mut own = RenderState::default();
        let shine = self.base_texture_export(holder, specular.material, &mut own, MaterialWalk::ModifiersOnly, None)?;
        let altered = shine.wet.is_some() || self.untracked_switch(&shine) || own.opacity_override.is_some() || own.final_blend.is_some() || own.color.is_some();
        if altered || own.env_map.is_none() || !own.uv.is_empty() || shine.texture.or(shine.cube).is_none() {
            return None;
        }
        for input in [glow.diffuse, glow.material, glow.mask] {
            self.still_bitmap(owner, input)?;
        }
        self.reflection_mask(holder, specular.mask)
    }

    pub(super) fn reflection_mask(&mut self, id: PackageId, material: i32) -> Option<(PackageId, usize)> {
        self.still_bitmap(id, material).filter(|&(id, export)| self.texture_at(id, export).is_some_and(|parsed| has_pixels(&parsed)))
    }

    fn still_bitmap(&mut self, id: PackageId, material: i32) -> Option<(PackageId, usize)> {
        self.bare_bitmap(id, material).filter(|&bitmap| self.unchanging(bitmap))
    }

    pub(super) fn can_share_alpha(&mut self, diffuse: MaterialId, mask: MaterialId) -> bool {
        let [Some(a), Some(b)] = [diffuse, mask].map(|bitmap| {
            if !self.unchanging(bitmap) {
                return None;
            }
            let parsed = self.texture_at(bitmap.0, bitmap.1)?;
            let texture = &parsed.texture;
            let mip = texture.mips.first()?;
            Some(([mip.width, mip.height], texture.clamp, texture.lod_set, texture.min_lod, crate::texture::saved_mip_count(texture)))
        }) else { return false };
        b.0 == [1, 1] || a == b
    }

    fn unchanging(&mut self, bitmap: (PackageId, usize)) -> bool {
        self.material_class(bitmap) != Some(MaterialClass::MovieTexture)
            && self.texture_at(bitmap.0, bitmap.1).is_some_and(|parsed| parsed.texture.animation.is_none())
            && self.procedural_picture(bitmap).is_none()
    }

    fn bare_bitmap(&mut self, id: PackageId, material: i32) -> Option<(PackageId, usize)> {
        let texture = self.resolve(id, material).0?.texture?;
        let mut at = self.export_of(id, material)?;
        // A tracked direct chain is still a bare bitmap. Never strip a modifier on the way.
        if at != texture {
            let reads = &self.switches.reads.as_ref()?.inputs;
            for _ in 0..reads.len() {
                at = reads.iter().find(|&&(switch, _)| switch == at)?.1?;
                if at == texture {
                    break;
                }
            }
        }
        (at == texture).then_some(texture)
    }

    pub(super) fn resolve(&mut self, id: PackageId, material: i32) -> (Option<Walk>, RenderState) {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut state, MaterialWalk::Through, None);
        (walk, state)
    }

    /// `cleared` is a switch whose saved material no longer counts.
    pub(super) fn drawn_walk(&mut self, id: PackageId, material: i32, cleared: Option<(PackageId, usize)>) -> Option<(Walk, RenderState)> {
        if material == 0 {
            return first_drawn(self.default_material(), |at| self.walk_or_fallback(at, cleared));
        }
        first_drawn(Some((id, material)), |at| self.walk_or_fallback(at, cleared))
            .or_else(|| self.walked_class(id, material).then(|| first_drawn(self.default_material(), |at| self.walk_or_fallback(at, cleared))).flatten())
    }

    fn material_class_name(&self, (id, export): (PackageId, usize)) -> Option<&str> {
        let (package, _) = self.data(id);
        package.object_name(package.exports.get(export)?.class_index)
    }

    pub fn material_class(&self, at: (PackageId, usize)) -> Option<MaterialClass> {
        self.material_class_name(at).and_then(MaterialClass::from_name)
    }

    fn walked_class(&mut self, id: PackageId, material: i32) -> bool {
        let Some((id, export)) = self.export_of(id, material) else { return false };
        self.material_class_name((id, export)).is_some_and(p2_assets::walked_material_class)
    }

    fn walk_or_fallback(&mut self, (id, material): (PackageId, i32), cleared: Option<(PackageId, usize)>) -> Result<(Walk, RenderState), Option<(PackageId, i32)>> {
        if cleared.is_some() && self.export_of(id, material) == cleared {
            return Err(self.fallback_material(id, material));
        }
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

    pub(super) fn alpha_source(&mut self, id: PackageId, material: i32) -> Option<(Opacity, RenderState)> {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut state, MaterialWalk::ModifiersOnly, None)?;
        let alpha = match (walk.texture, walk.stop) {
            (Some(texture), _) => Opacity::Texture(texture),
            (None, Some((.., StopKind::Constant(color)))) => Opacity::Constant(color[3]),
            (None, Some((.., StopKind::VertexColor))) => Opacity::Constant(255),
            _ => {
                let (walk, through) = self.resolve(id, material);
                state = through;
                match walk?.texture {
                    Some(texture) => Opacity::Texture(texture),
                    None => Opacity::Constant(state.color.map_or(255, |color| color[3])),
                }
            }
        };
        Some((alpha, state))
    }

    fn surface_class(&mut self, id: PackageId, material: i32) -> SurfaceClass {
        let Some((package, export)) = self.export_of(id, material) else { return SurfaceClass::Default };
        SurfaceClass::of(&self.material_names(package, export))
    }

    fn material_names(&self, package: PackageId, export: usize) -> Vec<&str> {
        let pkg = self.data(package).0;
        let mut names = vec![self.package_name(package)];
        let mut at = Some(export);
        while names.len() <= MOST_GROUPS
            && let Some(found) = at.and_then(|index| pkg.exports.get(index))
        {
            names.push(pkg.name(found.object_name));
            at = export_index(found.package_index);
        }
        names
    }

    fn specular_source(
        &mut self,
        id: PackageId,
        layer: p2_assets::SpecularLayer,
        outer: &[UvModifier],
        bake: bool,
        staged: bool,
    ) -> Option<(SpecularSource, Vec<UvModifier>)> {
        let (walk, state) = self.resolve(id, layer.material);
        let walk = walk?;
        let reflection = walk.combiner.and_then(|(id, export)| self.tinted_input(id, export)).filter(|(input, _)| input.picture.cube);
        let (picture, env_map, tint) = match reflection {
            Some((input, tint)) => (input.picture, input.env_map.or(state.env_map), Some(tint)),
            None => (walk.stage_picture()?, state.env_map, None),
        };
        let mask = match layer.mask {
            0 => SpecularMask::None,
            _ if layer.mask_is_diffuse => SpecularMask::BaseAlpha,
            reference => match self.alpha_source(id, reference)? {
                (Opacity::Texture(texture), mask_state) if bake && mask_state.uv.is_empty() => SpecularMask::Texture(texture),
                (Opacity::Texture(_), _) => return None,
                (Opacity::Constant(alpha), _) => SpecularMask::Constant(alpha),
            },
        };
        let own_coords = state.combiner_uv == 0 && state.combiner_uv_stream.is_none() && state.combiner_env_map.is_none();
        let bare = own_coords && !self.untracked_switch(&walk) && walk.opacity.is_none();
        // A nested Combiner can look like two still images if we walk only the first input of each side.
        if let Some(root) = walk.combiner.filter(|_| staged && bare && tint.is_none())
            && let Some(StageInput { picture, uv, env_map, .. }) = self.mixed_reflection(root)
        {
            let picture = StagePicture { wet: None, ..picture };
            let flat = SpecularSource { picture, combine: None, env_map, mask, tint: None, stages: Some(root) };
            return Some((flat, uv));
        }
        let uv = if picture.cube {
            Vec::new()
        } else if outer.is_empty() {
            state.uv
        } else {
            UvModifier::inherited(outer, state.coords_named).copied().chain(state.uv).collect()
        };
        let combine = walk.combiner.filter(|_| !picture.cube).and_then(|(id, export)| self.combine_source(id, export));
        Some((SpecularSource { picture, combine, env_map, mask, tint, stages: None }, uv))
    }

    pub fn specular_layer(&mut self, source: TextureSource) -> Option<(Picture, SpecularParams)> {
        let specular = source.specular?;
        Some((self.specular_image(specular)?, specular_params(source)?))
    }

    pub fn specular_image(&mut self, specular: SpecularSource) -> Option<Picture> {
        if specular.picture.cube {
            return self.cube_picture(specular.picture.texture, specular.tint, TextureDecode::Keep).map(Picture::still);
        }
        if let Some(image) = specular.combine.and_then(|combine| self.combined_image(combine, None)) {
            return Some(Picture::still(image));
        }
        self.stage_image(specular.picture)
    }

    pub(super) fn cube_faces(&mut self, (id, export): MaterialId) -> Option<CubeFaces> {
        let refs = self.with_objects(id, |objects, source| read_cubemap_faces(objects, source, export).ok())?;
        let faces = refs.into_iter().map(|reference| self.texture(id, reference)).collect::<Option<Vec<_>>>()?;
        let edge = faces.first()?.texture.mips.first()?.width;
        let chain = |face: &ParsedTexture| crate::texture::valid_mips(&face.texture, [edge; 2]).count();
        let levels = faces.iter().map(|face| chain(face)).min()?;
        if levels == 0 || faces.iter().any(|face| face.texture.format == TextureFormat::P8 && face.palette.is_none()) {
            return None;
        }
        Some(CubeFaces { faces, edge, levels })
    }

    pub(super) fn cube_picture(&mut self, at: MaterialId, tint: Option<[u16; 3]>, decode: TextureDecode) -> Option<Image> {
        let CubeFaces { faces, edge, levels } = self.cube_faces(at)?;
        let first = &faces[0].texture;
        let compressed = decode.block_format(first.format).filter(|_| {
            tint.is_none() && edge.is_multiple_of(4) && faces.iter().all(|face| face.texture.format == first.format)
        });
        let bytes = crate::texture::valid_mips(first, [edge; 2]).take(levels)
            .try_fold(0usize, |total, (source, rgba)| total.checked_add(if compressed.is_some() { source.len() } else { rgba }))?;
        let mut data = Vec::with_capacity(bytes.checked_mul(6)?);
        for face in &faces {
            for (level, (block, _)) in crate::texture::valid_mips(&face.texture, [edge; 2]).take(levels).enumerate() {
                if compressed.is_some() {
                    data.extend_from_slice(block);
                    continue;
                }
                let (_, _, mut pixels) = p2_assets::mip_rgba(&face.texture, level, face.palette.as_deref())?;
                if let Some(tint) = tint {
                    tint_texels(&mut pixels, tint);
                }
                data.extend_from_slice(pixels.as_flattened());
            }
        }
        let format = compressed.unwrap_or(wgpu_types::TextureFormat::Rgba8UnormSrgb);
        Some(crate::texture::cube_layers(edge, format, data, levels as u32, Some(first)))
    }

    pub fn detail_image(&mut self, source: TextureSource) -> Option<Picture> {
        self.bitmap_picture(source.detail?, TextureDecode::Keep)
    }

    fn movie_texture(&mut self, (package, export): (PackageId, usize)) -> Option<MovieTexture> {
        let (file, frame_rate) = self.with_objects(package, |objects, source| {
            let object = objects.read(source, export).ok()?;
            let (_, StoredValue::Str(file)) = object.get("MovieFilename", 0)? else { return None };
            let rate = match object.get("FrameRate", 0) {
                Some((_, StoredValue::Int(rate))) => *rate,
                _ => 30,
            };
            (!file.is_empty()).then(|| (file.clone(), rate))
        })?;
        let mut names = self.material_names(package, export);
        names[1..].reverse();
        Some(MovieTexture { path: names.join("."), file, frame_rate })
    }

    pub(super) fn bitmap_picture(&mut self, texture: (PackageId, usize), decode: TextureDecode) -> Option<Picture> {
        if let Some(procedural) = self.procedural_picture(texture) {
            return Some(procedural);
        }
        if self.material_class(texture) == Some(MaterialClass::MovieTexture)
            && let Some(movie) = self.movie_texture(texture)
        {
            let parsed = self.texture_at(texture.0, texture.1)?;
            let image = crate::texture::movie_poster(&parsed.texture, parsed.palette.as_deref())?;
            return Some(Picture::new(image, Some(ImageAnimation::Movie(Box::new(movie)))));
        }
        let (image, animation) = self.decoded_image(texture, decode)?;
        let flipbook = animation.and_then(|rates| self.flipbook(texture, rates, &image, |parsed| texture_image(&parsed.texture, parsed.palette.as_deref(), decode)));
        Some(Picture::new(image, flipbook))
    }

    fn decoded_image(&mut self, (id, export): (PackageId, usize), decode: TextureDecode) -> Option<(Image, Option<TextureAnimation>)> {
        let parsed = self.texture_at(id, export)?;
        Some((texture_image(&parsed.texture, parsed.palette.as_deref(), decode)?, parsed.texture.animation))
    }

    pub(super) fn flipbook(&mut self, head: MaterialId, animation: TextureAnimation, first: &Image, decode: impl Fn(&ParsedTexture) -> Option<Image>) -> Option<Flipbook> {
        let mut frames = vec![first.data.clone()?];
        let mut seen = vec![head];
        let mut repeat_from = 0;
        let (mut at, mut next) = (head, Some(animation.next));
        while let Some(reference) = next {
            at = self.export_of(at.0, reference)?;
            if let Some(frame) = seen.iter().position(|&previous| previous == at) {
                repeat_from = frame;
                break;
            }
            let parsed = self.texture_at(at.0, at.1)?;
            let image = decode(&parsed)?;
            let frame = image.data?;
            if frame.len() != frames[0].len() || image.texture_descriptor != first.texture_descriptor {
                return None;
            }
            frames.push(frame);
            seen.push(at);
            next = parsed.texture.animation.map(|animation| animation.next);
        }
        let clock = FlipbookClock::for_chain(frames.len(), repeat_from, animation.timing);
        (frames.len() > 1).then_some(Flipbook { frames, clock })
    }

    fn alpha_glow(&mut self, source: TextureSource) -> Option<Picture> {
        if !source.separate_reflection_mask() {
            return None;
        }
        let (id, export) = match (source.glow, source.specular.map(|specular| specular.mask)) {
            (Some(GlowSource::StageMask(texture)), _) | (_, Some(SpecularMask::Texture(texture))) => texture,
            (_, Some(SpecularMask::BaseAlpha)) if source.opacity.is_some() => source.texture?,
            (_, Some(SpecularMask::None | SpecularMask::BaseAlpha | SpecularMask::Constant(_)) | None) => return None,
        };
        let parsed = self.texture_at(id, export)?;
        let decode = |frame: &ParsedTexture| {
            let mut image = texture_image(&frame.texture, frame.palette.as_deref(), TextureDecode::Rgba)?;
            for texel in image.data.as_mut()?.as_chunks_mut::<4>().0 {
                texel[..3].fill(0);
            }
            Some(image)
        };
        let image = decode(&parsed)?;
        let animation = parsed.texture.animation.and_then(|timing| self.flipbook((id, export), timing, &image, decode));
        Some(Picture::new(image, animation))
    }

    fn glow_bake(&mut self, source: TextureSource) -> Option<(Image, Image)> {
        let Some(GlowSource::Baked([glow, mask])) = source.glow else { return None };
        let diffuse = source.texture?;
        let reflection = match source.specular {
            Some(SpecularSource { mask: SpecularMask::Texture(texture), .. }) => Some(texture),
            _ => None,
        };
        let mut decoded = FxHashMap::default();
        for texture in [diffuse, glow, mask].into_iter().chain(reflection) {
            if let Entry::Vacant(slot) = decoded.entry(texture) {
                slot.insert(self.rgba_at(texture)?);
            }
        }
        let pixels = |texture: (PackageId, usize)| view(&decoded[&texture]);
        if source.base_picture == BasePicture::GlowOverOpacity {
            return Some(crate::texture::glow_under_opacity(pixels(diffuse), pixels(glow), pixels(mask)));
        }
        Some(crate::texture::glow_with_reflection(pixels(diffuse), pixels(glow), pixels(mask), reflection.map(pixels)))
    }

    fn combine_source(&mut self, id: PackageId, export: usize) -> Option<CombineSource> {
        let combiner = self.combiner_at(id, export)?;
        let sides = [combiner.material1, combiner.material2].map(|input| (id, input));
        self.bitmap_pair(sides, (combiner.mask != 0).then_some((id, combiner.mask)), combiner.ops, Some((id, export)))
    }

    fn bitmap_pair(
        &mut self,
        sides: [(PackageId, i32); 2],
        mask: Option<(PackageId, i32)>,
        ops: CombineOps,
        enclosing: Option<MaterialId>,
    ) -> Option<CombineSource> {
        let [a, b] = sides;
        let material1 = self.still_texture(a.0, a.1, enclosing)?;
        let material2 = self.still_texture(b.0, b.1, enclosing)?;
        let mask = MaskInput::of(sides, mask).try_map(|&(id, input)| self.still_texture(id, input, enclosing))?;
        Some(CombineSource { ops, material1, material2, mask })
    }

    pub fn combined_source(
        &mut self,
        sides: [(PackageId, usize); 2],
        mask: Option<(PackageId, usize)>,
        ops: CombineOps,
    ) -> Option<(TextureSource, RenderState)> {
        let reference = |(id, export)| (id, export_reference(export));
        let combine = self.bitmap_pair(sides.map(reference), mask.map(reference), ops, None)?;
        let state = RenderState { blending: Some(Blending::Opaque), ..RenderState::default() };
        Some((TextureSource { texture: Some(combine.material1), combine: Some(combine), ..TextureSource::default() }, state))
    }

    fn still_texture(&mut self, id: PackageId, material: i32, enclosing: Option<MaterialId>) -> Option<(PackageId, usize)> {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut state, MaterialWalk::Through, enclosing)?;
        walk.texture.filter(|_| state.uv.is_empty())
    }

    fn combined_image(&mut self, combine: CombineSource, opacity: Option<Opacity>) -> Option<Image> {
        let (material1, material2) = (self.rgba_at(combine.material1)?, self.rgba_at(combine.material2)?);
        let pixels = combine.mask.try_map(|&mask| self.rgba_at(mask))?;
        let mask = pixels.try_map(|map| Some(Input::Bitmap(view(map))))?;
        let opacity = match opacity {
            Some(Opacity::Texture(texture)) => self.rgba_at(texture),
            Some(Opacity::Constant(alpha)) => Some((1, 1, vec![[alpha; 4]])),
            None => None,
        };
        crate::texture::combined_image(combine.ops, view(&material1), view(&material2), mask, opacity.as_ref().map(view))
    }

    pub fn source_layers(&mut self, source: TextureSource, decode: TextureDecode) -> Option<SourceLayers> {
        if let Some(GlowSource::DiffuseMask(mask)) = source.glow {
            return Some(SourceLayers { picture: self.unbaked_image(source, decode)?, glow: self.bitmap_picture(mask, decode) });
        }
        if let Some(GlowSource::Moving { color, mask }) = source.glow
            && let Some(base) = source.texture
            && let Some((glow, _)) = self.decoded_image(color, TextureDecode::Rgba)
            && let Some(picture) = if base == mask { self.bitmap_picture(base, decode) } else { self.masked_picture(base, mask) }
        {
            return Some(SourceLayers { picture, glow: Some(Picture::still(glow)) });
        }
        let (baked, glow) = self.glow_bake(source).unzip();
        let picture = match baked.filter(|_| source.opacity.is_none() && source.base_picture != BasePicture::Original) {
            Some(image) => Picture::still(image),
            None => self.unbaked_image(source, decode)?,
        };
        let glow = glow.map(Picture::still).or_else(|| self.alpha_glow(source));
        Some(SourceLayers { picture, glow })
    }

    pub(super) fn unbaked_image(&mut self, source: TextureSource, decode: TextureDecode) -> Option<Picture> {
        if let Some(combine) = source.combine
            && let Some(image) = self.combined_image(combine, source.opacity)
        {
            // A raw input clock would replace the combined pixels on its first tick.
            return Some(Picture::still(image));
        }
        if source.opacity.is_none()
            && let (Some(wet), Some(texture)) = (source.wet, source.texture)
            && let Some(picture) = self.wet_picture(wet, texture)
        {
            return Some(picture);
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
            (Some(Opacity::Texture(texture)), _) => Some(texture),
            (None, Some(SpecularSource { mask: SpecularMask::Texture(texture), .. }))
                if source.base_picture == BasePicture::Coverage || !source.separate_reflection_mask() => Some(texture),
            (None, _) => None,
        };
        mask.and_then(|mask| self.masked_picture(base, mask)).or_else(|| self.bitmap_picture(base, decode))
    }

    fn masked_picture(&mut self, base: (PackageId, usize), mask: (PackageId, usize)) -> Option<Picture> {
        let (base, mask) = (self.texture_at(base.0, base.1)?, self.texture_at(mask.0, mask.1)?);
        texture_with_opacity(&base.texture, base.palette.as_deref(), &mask.texture, mask.palette.as_deref()).map(Picture::still)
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
        enclosing: Option<MaterialId>,
    ) -> Option<Walk> {
        let (mut opacity, mut opacity_owner) = (None, id);
        let mut wet = None;
        let mut combiner = None;
        let mut glow = None;
        let mut detail = None;
        let mut specular = None;
        let mut switch = None;
        let mut path = Vec::new();
        let mut hops = 0;
        // A chain can cross packages and return to the same switch through a modifier.
        for _ in 0..MAX_HOPS * p2_assets::MAX_MATERIAL_DEPTH {
            // Only a loop that passes a switch can open again.
            let above = enclosing.filter(|&(package, _)| package == id && switch.is_some());
            let mut trace = SwitchTrace { enclosing: above.map(|(_, export)| export_reference(export)), returned: false };
            let found = self.with_objects(id, |objects, source| material_segment(objects, source, material, &mut *state, mode, Some(&mut trace)));
            if trace.returned && let Some(reads) = &mut self.switches.reads {
                reads.cycle = true;
            }
            let found = found.ok()?;
            let export = |reference: Option<i32>| reference.and_then(export_index).map(|export| (id, export));
            match state.opacity_override {
                Some(OpacityOverride { material, outer: true, color_input, .. }) => {
                    if let Some(input) = color_input.filter(|_| opacity.is_none() && state.opacity.is_some())
                        && let Some(input) = self.export_of(id, input)
                        && self.export_of(opacity_owner, material) == Some(input)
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
                BaseTexture::Stop(StopKind::Switch, reference) => {
                    let at = (id, export_index(reference)?);
                    if path.contains(&at) {
                        if let Some(reads) = &mut self.switches.reads {
                            reads.cycle = true;
                        }
                        return None;
                    }
                    path.push(at);
                    let (package, next) = self.switch_input(at)?;
                    if package != id && let Some(held) = &mut state.opacity_override {
                        held.outer = true;
                    }
                    (id, material) = (package, export_reference(next));
                }
                BaseTexture::Stop(kind, export) => return walk(None, None, Some((id, export_index(export)?, kind))),
                BaseTexture::None if state.blending == Some(Blending::Invisible) => return walk(None, None, None),
                BaseTexture::None => return None,
                BaseTexture::Import(import) => {
                    hops += 1;
                    if hops >= MAX_HOPS {
                        return None;
                    }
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

fn tint_texels(texels: &mut [[u8; 4]], tint: [u16; 3]) {
    for texel in texels {
        for (c, t) in texel[..3].iter_mut().zip(tint) {
            *c = ((u32::from(*c) * u32::from(t) + 127) / 255).min(255) as u8;
        }
    }
}

fn has_pixels(ParsedTexture { texture, palette }: &ParsedTexture) -> bool {
    let Some(mip) = texture.mips.first() else { return false };
    let bytes = texture.format.mip_bytes(mip.width, mip.height);
    bytes > 0 && mip.data.len() >= bytes && (texture.format != TextureFormat::P8 || palette.is_some())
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
