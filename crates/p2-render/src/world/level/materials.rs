use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bevy::asset::{AssetId, Handle};
use bevy::image::Image;
use bevy::math::{UVec2, Vec2};
use p2_assets::{CombineOps, FinalBlend, RenderState};
use p2_bevy_assets::library::{Game, GlowSource, Picture, SourceLayers, export_reference, SpecularMask, SpecularSource, StagePicture, TextureSource, UnlitPicture, specular_params};
use p2_bevy_assets::TextureDecode;
use p2_package::PackageId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::SceneAssets;
use super::switches::is_switch;
use crate::world::scene::{MaterialImages, ModelView, WorldPassUse};
use crate::world::shader_layers::{STAGE_CUBE, STAGE_TEXTURES, SkinColor, StageCoords, StageImages, StageRole, StageSlot, fixed_sides, tinted};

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
        state.two_sided = fixed_sides(state).unwrap_or(two_sided);
        state.color_blend |= alpha_blend;
        // A switch can later select a material without the ColorModifier that hides this colour.
        if !state.color_modifier || state.switch.is_some() {
            images.skin = Some(SkinColor { color, two_sided, alpha_blend, ..SkinColor::default() });
        }
        if state.color_modifier {
            return;
        }
        if state.combiner.is_some() || images.stages.as_ref().is_some_and(|images| images.role == StageRole::Diffuse) {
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
    images: Mutex<FxHashMap<(TextureSource, Option<(PackageId, usize)>), Arc<OnceLock<Option<MaterialImages>>>>>,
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
            .get_or_init(|| game.with_material_choices(&mut FxHashMap::default(), |game| {
                let (mut source, mut state) = game.material_source(package, material)?;
                if is_switch(game, package, material)
                    && let Some(switch) = game.export_of(package, material)
                    && source.switch != Some(switch)
                {
                    source.switch = Some(switch);
                    state.switch = Some(export_reference(switch.1));
                }
                let root = if source.switch.is_some() { game.export_of(package, material) } else { None };
                let mut found = self.source_images(game, t, source, root)?;
                if root.is_some() {
                    found.stages = found.stages.filter(|images| switch_stages(images, &state));
                }
                if found.stages.is_none() && source.cube_base {
                    return None;
                }
                Some(MaterialImages { state, ..found })
            }).0)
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
                Some(MaterialImages { state, skin, ..self.source_images(game, t, TextureSource::default(), None)? })
            }
            SkinMaterial::Combined(combined) => {
                let materials = [game.export_by_path(&combined.material1)?, game.export_by_path(&combined.material2)?];
                let mask = match &combined.mask {
                    Some(mask) => Some(game.export_by_path(mask)?),
                    None => None,
                };
                let (source, state) = game.combined_source(materials, mask, combined.ops)?;
                Some(MaterialImages { state, ..self.source_images(game, t, source, None)? })
            }
            SkinMaterial::Tinted(tinted) => {
                let (package, export) = game.export_by_path(&tinted.material)?;
                let mut images = self.images(game, t, package, export_reference(export))?;
                tinted.apply(&mut images);
                Some(images)
            }
        }
    }

    fn source_images<S: SceneAssets>(&self, game: &mut Game, t: &mut S, source: TextureSource, root: Option<(PackageId, usize)>) -> Option<MaterialImages> {
        entry_cell(&self.images, (source, root))
            .get_or_init(|| {
                let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep)?;
                let handle = t.add_picture(picture);
                let detail = source.detail.and_then(|key| {
                    entry_cell(&self.details, key).get_or_init(|| game.detail_image(source).map(|detail| t.add_picture(detail))).clone()
                });
                let specular = source.specular.and_then(|specular| {
                    let key = SpecularSource { mask: SpecularMask::None, env_map: None, stages: None, ..specular };
                    let cube = entry_cell(&self.speculars, key).get_or_init(|| game.specular_image(specular).map(|cube| t.add_picture(cube))).clone()?;
                    Some((cube, specular_params(source)?))
                });
                let stages = stage_images(game, source, |game, key| {
                    entry_cell(&self.stage_images, key).get_or_init(|| {
                        let picture = game.stage_image(key)?;
                        let size = picture.image().size().as_vec2().to_array();
                        Some((t.add_picture(picture), size))
                    }).clone()
                }).map(Arc::new);
                // Without the staged colour a black mask alone would dim the fallback picture.
                let glow = glow.filter(|_| stages.is_some() || !matches!(source.glow, Some(GlowSource::StageMask(_)))).map(|glow| t.add_picture(glow));
                Some(MaterialImages { image: handle, glow, detail, specular, stages, skin: None, state: RenderState::default() })
            })
            .clone()
    }
}

// A switch cannot rebuild the section's vertex colours or remap its UV streams after loading.
pub(super) fn switch_stages(images: &StageImages, state: &RenderState) -> bool {
    let above = StageCoords::above(state);
    !images.vertex_opacity && images.program.stages.iter().filter_map(|stage| stage.texture.as_ref())
        .all(|slot| !matches!(slot.coords.or(above), StageCoords::Stream(1..)))
}

pub(super) fn stage_images(
    game: &mut Game,
    source: TextureSource,
    mut load: impl FnMut(&mut Game, StagePicture) -> Option<(Handle<Image>, [f32; 2])>,
) -> Option<StageImages> {
    let (program, role) = match (source.coverage_program(), source.stages) {
        (Some(program), _) => (program, StageRole::Diffuse),
        (None, Some(steps)) => (game.combiner_program(steps)?, StageRole::Diffuse),
        (None, None) => (game.combiner_program(source.specular?.stages?)?, StageRole::Specular),
    };
    let (mut textures, mut cube) = (Vec::new(), None);
    let mut slots = FxHashMap::default();
    let program = program.try_map(|input| {
        let key = input.picture;
        let (slot, size) = if let Some(&known) = slots.get(&key) {
            known
        } else {
            if (key.cube && cube.is_some()) || (!key.cube && textures.len() == STAGE_TEXTURES) {
                return None;
            }
            let (handle, size) = load(game, key)?;
            let slot = if key.cube {
                cube = Some(handle);
                STAGE_CUBE
            } else {
                textures.push(handle);
                textures.len() as u32
            };
            slots.insert(key, (slot, size));
            (slot, size)
        };
        let coords = StageCoords::of(&input);
        Some(StageSlot { slot, uv: input.uv, size, coords })
    })?;
    let vertex_opacity = role == StageRole::Diffuse && source.opacity.is_some()
        && matches!(program.stages.as_slice(), [stage] if stage.alpha.arg1.source == p2_assets::combiner::Source::Diffuse);
    let glow_mask = matches!(source.glow, Some(GlowSource::StageMask(_)));
    Some(StageImages { role, program, vertex_opacity, glow_mask, textures, cube })
}

#[derive(Clone)]
pub struct ProjectorImage {
    pub image: Handle<Image>,
    pub size: Vec2,
    pub final_blend: Option<FinalBlend>,
    pub uv: Option<Handle<Image>>,
}

pub fn projector_image(game: &mut Game, mut add: impl FnMut(Picture) -> Handle<Image>, texture: &str) -> Option<ProjectorImage> {
    let (package, export) = game.export_by_path(texture)?;
    let material = export_reference(export);
    let UnlitPicture { picture, state, clamp } = game.unlit_picture(package, material)?;
    let size = game.material_size(package, material).map_or_else(|| picture.image().size(), UVec2::from_array).as_vec2();
    let uv = if state.uv.is_empty() {
        None
    } else {
        picture.projector_uv(state.uv, size.to_array(), clamp)
    };
    Some(ProjectorImage { image: add(picture), size, final_blend: state.final_blend, uv: uv.map(add) })
}

pub struct SwitchImage {
    pub(crate) image: AssetId<Image>,
    pub(crate) whole: bool,
    pub(crate) shown: RenderState,
}

pub fn switched_images(game: &mut Game, materials: &MaterialCache) -> Vec<((PackageId, usize), SwitchImage)> {
    let cache = materials.cache.lock().unwrap_or_else(PoisonError::into_inner);
    let images = materials.images.lock().unwrap_or_else(PoisonError::into_inner);
    // Every user of a switched image is the same export, so any one of them speaks for it.
    let mut user_of: FxHashMap<AssetId<Image>, (PackageId, i32, &RenderState)> = FxHashMap::default();
    for (&(package, material), used) in cache.iter() {
        if let Some(Some(used)) = used.get() {
            user_of.insert(used.image.id(), (package, material, &used.state));
        }
    }
    let mut switched = Vec::new();
    for ((source, _), found) in images.iter() {
        let (Some(switch), Some(Some(found))) = (source.switch, found.get()) else { continue };
        let image = found.image.id();
        let Some(&(package, material, state)) = user_of.get(&image) else { continue };
        let Some(root) = game.export_of(package, material) else { continue };
        switched.push((root, SwitchImage { image, whole: root == switch, shown: state.clone() }));
    }
    switched
}

pub fn mark_restyled<'a>(models: &mut [ModelView], switches: impl Iterator<Item = &'a SwitchImage>) {
    let restyled: FxHashSet<AssetId<Image>> = switches.map(|switch| switch.image).collect();
    for section in models.iter_mut().flat_map(|model| &mut model.sections) {
        if section.texture.as_ref().is_some_and(|texture| restyled.contains(&texture.id())) {
            section.world_pass = WorldPassUse::CastOnly;
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/materials.rs"]
mod tests;
