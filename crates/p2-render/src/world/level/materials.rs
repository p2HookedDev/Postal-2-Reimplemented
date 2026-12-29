use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bevy::asset::{AssetId, Handle};
use bevy::image::Image;
use bevy::math::Vec2;
use p2_assets::{CombineOps, FinalBlend, RenderState};
use p2_bevy_assets::library::{Game, Picture, SourceLayers, export_reference, SpecularMask, SpecularSource, StagePicture, TextureSource, specular_params};
use p2_bevy_assets::TextureDecode;
use p2_package::PackageId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::SceneAssets;
use super::switches::is_switch;
use crate::world::scene::{MaterialImages, ModelView, WorldPassUse};
use crate::world::shader_layers::{STAGE_CUBE, STAGE_TEXTURES, SkinColor, StageCoords, StageImages, StageSlot, tinted};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SkinMaterial {
    Path(String),
    Constant { color: [u8; 4], two_sided: bool, alpha_blend: bool },
    Combined(CombinedSkin),
    Tinted(TintedSkin),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TintedSkin {
    pub material: String,
    pub color: [u8; 4],
    pub two_sided: bool,
    pub alpha_blend: bool,
}

impl TintedSkin {
    pub(crate) fn apply(&self, images: &mut MaterialImages) {
        let &Self { color, two_sided, alpha_blend, .. } = self;
        let state = &mut images.state;
        state.two_sided |= two_sided;
        state.color_blend |= alpha_blend;
        // A switch can later select a material without the ColorModifier that hides this colour.
        if !state.color_modifier || state.switch.is_some() {
            images.skin = Some(SkinColor { color, two_sided, alpha_blend, ..SkinColor::default() });
        }
        if state.color_modifier {
            return;
        }
        if state.combiner.is_some() || images.stages.is_some() {
            state.combiner_color = Some(tinted(color, state.combiner_color));
        }
        if let Some(fade) = &mut state.fade {
            fade.outer = Some(tinted(color, fade.outer));
        }
        state.multiply_color(color);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CombinedSkin {
    pub material1: String,
    pub material2: String,
    pub mask: Option<String>,
    pub ops: CombineOps,
}

impl SkinMaterial {
    pub fn take_color(&mut self) -> Option<[u8; 4]> {
        match self {
            Self::Constant { color, .. } | Self::Tinted(TintedSkin { color, .. }) => Some(std::mem::replace(color, [255; 4])),
            Self::Combined(_) | Self::Path(_) => None,
        }
    }
}

#[derive(Default)]
pub struct MaterialCache {
    cache: Mutex<FxHashMap<(PackageId, i32), Arc<OnceLock<Option<MaterialImages>>>>>,
    images: Mutex<FxHashMap<TextureSource, Arc<OnceLock<Option<MaterialImages>>>>>,
    details: Mutex<FxHashMap<(PackageId, usize), Arc<OnceLock<Option<Handle<Image>>>>>>,
    speculars: Mutex<FxHashMap<SpecularSource, Arc<OnceLock<Option<Handle<Image>>>>>>,
    stage_images: Mutex<FxHashMap<StagePicture, Arc<OnceLock<Option<(Handle<Image>, [f32; 2])>>>>>,
}

fn entry_cell<K: Hash + Eq, V>(map: &Mutex<FxHashMap<K, Arc<OnceLock<V>>>>, key: K) -> Arc<OnceLock<V>> {
    Arc::clone(map.lock().unwrap_or_else(PoisonError::into_inner).entry(key).or_default())
}

impl MaterialCache {
    pub fn images<S: SceneAssets>(&self, game: &mut Game, t: &mut S, package: PackageId, material: i32) -> Option<MaterialImages> {
        entry_cell(&self.cache, (package, material))
            .get_or_init(|| {
                let (mut source, mut state) = game.material_source(package, material)?;
                if is_switch(game, package, material)
                    && let Some(switch) = game.export_of(package, material)
                    && source.switch != Some(switch)
                {
                    source.switch = Some(switch);
                    source.stages = source.stages.filter(|_| source.texture.is_none());
                    state.switch = Some(export_reference(switch.1));
                }
                Some(MaterialImages { state, ..self.source_images(game, t, source)? })
            })
            .clone()
    }

    pub fn skin_at<S: SceneAssets>(&self, game: &mut Game, t: &mut S, skins: &[Option<SkinMaterial>], slot: usize) -> Option<MaterialImages> {
        let mut images = self.skin_images(game, t, skins.get(slot)?.as_ref()?)?;
        if let Some(skin) = &mut images.skin {
            skin.slot = slot;
        }
        Some(images)
    }

    pub fn skin_images<S: SceneAssets>(&self, game: &mut Game, t: &mut S, skin: &SkinMaterial) -> Option<MaterialImages> {
        match skin {
            SkinMaterial::Path(path) => {
                let (package, export) = game.export_by_path(path)?;
                self.images(game, t, package, export_reference(export))
            }
            &SkinMaterial::Constant { color, two_sided, alpha_blend } => {
                let state = RenderState { color: Some(color), two_sided, color_blend: alpha_blend, ..RenderState::default() };
                let skin = Some(SkinColor { color, two_sided, alpha_blend, ..SkinColor::default() });
                Some(MaterialImages { state, skin, ..self.source_images(game, t, TextureSource::default())? })
            }
            SkinMaterial::Combined(combined) => {
                let materials = [game.export_by_path(&combined.material1)?, game.export_by_path(&combined.material2)?];
                let mask = match &combined.mask {
                    Some(mask) => Some(game.export_by_path(mask)?),
                    None => None,
                };
                let (source, state) = game.combined_source(materials, mask, combined.ops)?;
                Some(MaterialImages { state, ..self.source_images(game, t, source)? })
            }
            SkinMaterial::Tinted(tinted) => {
                let (package, export) = game.export_by_path(&tinted.material)?;
                let mut images = self.images(game, t, package, export_reference(export))?;
                tinted.apply(&mut images);
                Some(images)
            }
        }
    }

    fn source_images<S: SceneAssets>(&self, game: &mut Game, t: &mut S, source: TextureSource) -> Option<MaterialImages> {
        entry_cell(&self.images, source)
            .get_or_init(|| {
                let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep)?;
                let handle = t.add_picture(picture);
                let glow = glow.map(|glow| t.add_image(glow));
                let detail = source.detail.and_then(|key| {
                    entry_cell(&self.details, key).get_or_init(|| game.detail_image(source).map(|detail| t.add_picture(detail))).clone()
                });
                let specular = source.specular.and_then(|specular| {
                    let key = SpecularSource { mask: SpecularMask::None, env_map: None, ..specular };
                    let cube = entry_cell(&self.speculars, key).get_or_init(|| game.specular_image(specular).map(|cube| t.add_picture(cube))).clone()?;
                    Some((cube, specular_params(source)?))
                });
                let stages = self.stage_images(game, t, source).map(Arc::new);
                Some(MaterialImages { image: handle, glow, detail, specular, stages, skin: None, state: RenderState::default() })
            })
            .clone()
    }

    fn stage_images<S: SceneAssets>(&self, game: &mut Game, t: &mut S, source: TextureSource) -> Option<StageImages> {
        let combiner = source.stages?;
        let (mut textures, mut cube): (Vec<(StagePicture, Handle<Image>)>, Option<(StagePicture, Handle<Image>)>) = (Vec::new(), None);
        let program = game.combiner_program(combiner)?.try_map(|input| {
            let key = input.picture;
            let (handle, size) = entry_cell(&self.stage_images, key)
                .get_or_init(|| {
                    let picture = game.stage_image(key)?;
                    let size = picture.image().size().as_vec2().to_array();
                    Some((t.add_picture(picture), size))
                })
                .clone()?;
            let slot = if key.cube {
                match &cube {
                    Some((held, _)) if *held != key => return None,
                    _ => cube = Some((key, handle)),
                }
                STAGE_CUBE
            } else {
                let at = match textures.iter().position(|(held, _)| *held == key) {
                    Some(at) => at,
                    None if textures.len() < STAGE_TEXTURES => {
                        textures.push((key, handle));
                        textures.len() - 1
                    }
                    None => return None,
                };
                at as u32 + 1
            };
            let coords = StageCoords::of(&input);
            Some(StageSlot { slot, uv: input.uv, size, coords })
        })?;
        let vertex_opacity = source.opacity.is_some()
            && matches!(program.stages.as_slice(), [stage] if stage.alpha.arg1.source == p2_assets::combiner::Source::Diffuse);
        Some(StageImages { program, vertex_opacity, textures: textures.into_iter().map(|(_, handle)| handle).collect(), cube: cube.map(|(_, handle)| handle) })
    }
}

pub fn projector_image(game: &mut Game, add: impl FnOnce(Picture) -> Handle<Image>, texture: &str) -> Option<(Handle<Image>, Vec2, Option<FinalBlend>)> {
    let (package, export) = game.export_by_path(texture)?;
    let texture = game.material_texture(package, export_reference(export), TextureDecode::Keep)?;
    let size = texture.picture.image().size().as_vec2();
    Some((add(texture.picture), size, texture.state.final_blend))
}

pub struct SwitchImage {
    pub(crate) image: AssetId<Image>,
    pub(crate) whole: bool,
    pub(crate) shown: RenderState,
}

pub fn switched_images(game: &mut Game, materials: &MaterialCache) -> Vec<((PackageId, usize), SwitchImage)> {
    let cache = materials.cache.lock().unwrap_or_else(PoisonError::into_inner);
    let images = materials.images.lock().unwrap_or_else(PoisonError::into_inner);
    let mut users_of: FxHashMap<AssetId<Image>, Vec<(PackageId, i32, &MaterialImages)>> = FxHashMap::default();
    for (&(package, material), used) in cache.iter() {
        if let Some(Some(used)) = used.get() {
            users_of.entry(used.image.id()).or_default().push((package, material, used));
        }
    }
    let mut switched = Vec::new();
    for (source, found) in images.iter().filter(|(source, _)| source.wet.is_none()) {
        let (Some(switch), Some(Some(found))) = (source.switch, found.get()) else { continue };
        let image = found.image.id();
        let users = users_of.get(&image).map_or(&[][..], Vec::as_slice);
        let whole = !users.is_empty() && users.iter().all(|&(package, material, _)| game.export_of(package, material) == Some(switch));
        if whole || (source.combine.is_none() && source.opacity.is_none() && source.glow.is_none()) {
            let shown = users.first().map_or_else(RenderState::default, |(_, _, used)| used.state.clone());
            switched.push((switch, SwitchImage { image, whole, shown }));
        }
    }
    switched
}

pub fn mark_restyled<'a>(models: &mut [ModelView], switches: impl Iterator<Item = &'a SwitchImage>) {
    let restyled: FxHashSet<AssetId<Image>> = switches.filter(|switch| switch.whole).map(|switch| switch.image).collect();
    for section in models.iter_mut().flat_map(|model| &mut model.sections) {
        if section.texture.as_ref().is_some_and(|texture| restyled.contains(&texture.id())) {
            section.world_pass = WorldPassUse::CastOnly;
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/materials.rs"]
mod tests;
