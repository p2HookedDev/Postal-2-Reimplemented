use std::collections::{HashMap, HashSet};

use bevy::asset::{AssetId, Assets, Handle};
use bevy::ecs::prelude::{Commands, Resource};
use bevy::image::Image;
use p2_assets::{MaterialClass, RenderState};
use p2_bevy_assets::TextureDecode;
use p2_bevy_assets::library::{BasePicture, Game, GlowSource, ImageAnimation, MaterialChoices, Picture, SourceLayers, SpecularMask, SwitchReads, TextureSource, export_reference};
use p2_package::PackageId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::SwitchImage;
use crate::effects::animated_images::AnimatedImages;
use crate::world::scene::{MaterialImages, SectionView};
use crate::world::view::{SwitchedLook, rebind_materials, restyle_switched};

type Export = (PackageId, usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Choice {
    Material(Export),
    Cleared(Export),
    DefaultMaterial(PackageId),
}

struct Displayed {
    choice: Choice,
    reads: SwitchReads,
    base: Option<(Export, Option<Export>)>,
}

// A layer-only change must leave a playing bitmap or water simulation in place.
fn independent_base(source: TextureSource) -> Option<(Export, Option<Export>)> {
    let masked = source.base_picture != BasePicture::Original && source.specular.is_some_and(|layer| matches!(layer.mask, SpecularMask::Texture(_)));
    let baked = matches!(source.glow, Some(GlowSource::Baked(_) | GlowSource::Moving { .. }));
    if masked || baked || source.opacity.is_some() || source.combine.is_some() || source.stages.is_some() {
        return None;
    }
    Some((source.texture?, source.wet))
}

#[derive(Resource, Default)]
pub struct MaterialSwitches {
    images: FxHashMap<Export, Vec<SwitchImage>>,
    targets: FxHashMap<Choice, (SwitchReads, Option<SwitchTarget>)>,
    selected: MaterialChoices,
    fallbacks: FxHashMap<Export, Option<Export>>,
    // A background model can finish with the saved choice after other copies have changed.
    shown: FxHashMap<AssetId<Image>, Option<Displayed>>,
    refresh: bool,
}

impl MaterialSwitches {
    pub fn adopt(&mut self, game: &Game, built: &Game, switches: Vec<((PackageId, usize), SwitchImage)>) {
        self.extend(switches.into_iter().filter_map(|((id, export), drawn)| Some(((game.same_package(built, id)?, export), drawn))));
    }

    pub fn needs_refresh(&self) -> bool {
        self.refresh
    }
}

impl Extend<((PackageId, usize), SwitchImage)> for MaterialSwitches {
    fn extend<I: IntoIterator<Item = ((PackageId, usize), SwitchImage)>>(&mut self, switches: I) {
        for (switch, image) in switches {
            self.refresh |= !self.selected.is_empty();
            self.images.entry(switch).or_default().push(image);
        }
    }
}

struct SwitchTarget {
    base: Option<(Export, Option<Export>)>,
    image: Image,
    animation: Option<ImageAnimation>,
    layer_animations: Vec<(AssetId<Image>, Option<ImageAnimation>)>,
    now: MaterialImages,
}

pub fn switch_materials(game: &mut Game, switches: &mut MaterialSwitches, images: &mut Assets<Image>, commands: &mut Commands, changes: Vec<(String, Option<String>)>) {
    let MaterialSwitches { images: surfaces, targets, selected, fallbacks, shown, refresh } = switches;
    let mut changed = std::mem::take(refresh);
    for (switch, material) in changes {
        let Some(switch) = game.export_by_path(&switch) else { continue };
        let choice = match material {
            Some(path) => {
                let Some(target) = game.export_by_path(&path) else { continue };
                Some(target)
            }
            None => None,
        };
        let held = selected.entry(switch).or_insert_with(|| game.saved_switch_target(switch.0, switch.1));
        changed |= *held != choice;
        *held = choice;
    }
    if !changed {
        return;
    }
    let (mut switched, mut looks, mut animations) = (HashSet::new(), HashMap::new(), Vec::new());
    for (&root, surfaces) in surfaces {
        let direct = surfaces.first().is_some_and(|surface| surface.whole);
        let choice = if direct {
            let Some(choice) = followed(game, fallbacks, root, |game, at| *selected.entry(at).or_insert_with(|| game.saved_switch_target(at.0, at.1))) else { continue };
            choice
        } else {
            Choice::Material(root)
        };
        for surface in surfaces {
            let shown = shown.entry(surface.image).or_insert_with(|| {
                let initial = if direct { followed(game, fallbacks, root, |game, at| game.saved_switch_target(at.0, at.1))? } else { choice };
                let (saved, reads) = game.with_material_choices(&mut MaterialChoices::default(), |game| initial.source(game));
                Some(Displayed { choice: initial, reads, base: saved.and_then(|(source, _)| independent_base(source)) })
            });
            if shown.as_ref().is_some_and(|previous| previous.choice == choice && current(&previous.reads, selected)) {
                continue;
            }

            let (reads, target) = match targets.entry(choice) {
                std::collections::hash_map::Entry::Occupied(entry) if current(&entry.get().0, selected) => entry.into_mut(),
                entry => {
                    let (target, reads) = game.with_material_choices(selected, |game| switch_target(game, images, choice));
                    if reads.cycle {
                        continue;
                    }
                    entry.insert_entry((reads, target)).into_mut()
                }
            };
            let Some(SwitchTarget { base, image, now, animation, layer_animations }) = target else { continue };
            let moving = animation.is_some();
            let keep = moving && base.is_some() && shown.as_ref().is_some_and(|held| held.choice == choice && held.base == *base);
            if !keep {
                let Some(mut drawn) = images.get_mut(surface.image) else { continue };
                *drawn = image.clone();
                animations.push((surface.image, animation.take()));
            } else if !images.contains(surface.image) {
                continue;
            }
            *shown = Some(Displayed { choice, reads: reads.clone(), base: *base });
            switched.insert(surface.image);
            animations.append(layer_animations);
            let was = MaterialImages { state: std::mem::replace(&mut surface.shown, now.state.clone()), ..MaterialImages::default() };
            let (was, mut now) = (SectionView::textured(Handle::default(), Some(was)), SectionView::textured(Handle::default(), Some(now.clone())));
            now.layers.params.mark_switchable();
            looks.insert(surface.image, SwitchedLook { was, now });
            if moving {
                targets.remove(&choice);
            }
        }
    }
    if !switched.is_empty() {
        commands.queue(move |world: &mut bevy::ecs::world::World| {
            if let Some(mut animated) = world.get_resource_mut::<AnimatedImages>() {
                for (id, animation) in animations {
                    animated.replace(id, animation);
                }
            }
            rebind_materials(world, &switched);
            restyle_switched(world, &looks);
        });
    }
}

fn followed(
    game: &mut Game,
    fallbacks: &mut FxHashMap<Export, Option<Export>>,
    switch: Export,
    mut selection: impl FnMut(&mut Game, Export) -> Option<Export>,
) -> Option<Choice> {
    let mut cleared = FxHashSet::default();
    let mut start = switch;
    loop {
        let mut passed = FxHashSet::default();
        let mut at = start;
        while let Some(next) = selection(game, at) {
            if !is_switch(game, next.0, export_reference(next.1)) {
                return Some(Choice::Material(next));
            }
            if next == start || !passed.insert(next) {
                return None;
            }
            at = next;
        }
        let Some(fallback) = *fallbacks.entry(start).or_insert_with(|| fallback_switch(game, start)) else {
            return Some(Choice::Cleared(start));
        };
        if fallback == switch || !cleared.insert(fallback) {
            return Some(Choice::DefaultMaterial(switch.0));
        }
        start = fallback;
    }
}

fn fallback_switch(game: &mut Game, (package, switch): Export) -> Option<Export> {
    let (package, fallback) = game.fallback_material(package, export_reference(switch))?;
    if is_switch(game, package, fallback) { game.export_of(package, fallback) } else { None }
}

// An import names its class, so this never opens the package that holds the object.
pub(super) fn is_switch(game: &Game, package: PackageId, material: i32) -> bool {
    let (package, _) = game.data(package);
    let class = match material {
        0 => None,
        1.. => package.exports.get(material as usize - 1).and_then(|export| package.object_name(export.class_index)),
        _ => package.imports.get(material.unsigned_abs() as usize - 1).map(|import| package.name(import.class_name)),
    };
    class.and_then(MaterialClass::from_name) == Some(MaterialClass::MaterialSwitch)
}

// The selection table only grows during a scene. An unreported input still has its saved value.
fn current(reads: &SwitchReads, selected: &MaterialChoices) -> bool {
    !reads.cycle && reads.inputs.iter().all(|(switch, input)| selected.get(switch).is_none_or(|choice| choice == input))
}

impl Choice {
    fn source(self, game: &mut Game) -> Option<(TextureSource, RenderState)> {
        match self {
            Self::Material((package, export)) => game.material_source(package, export_reference(export)),
            Self::Cleared((package, switch)) => game.cleared_switch_source(package, switch),
            Self::DefaultMaterial(package) => game.material_source(package, 0),
        }
    }
}

fn switch_target(game: &mut Game, images: &mut Assets<Image>, choice: Choice) -> Option<SwitchTarget> {
    let (source, state) = choice.source(game)?;
    let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep)?;
    let (mut image, animation) = picture.into_parts();
    // Force a full mip upload. WGPU still gives the allocated texture COPY_DST for later animation.
    image.texture_descriptor.usage.remove(bevy::render::render_resource::TextureUsages::COPY_DST);
    let mut layer_animations = Vec::new();
    let mut add_layer = |picture: Picture, animated: &mut Vec<_>| {
        let (image, animation) = picture.into_parts();
        let handle = images.add(image);
        if animation.is_some() {
            animated.push((handle.id(), animation));
        }
        handle
    };
    let stages = super::materials::stage_images(game, source, |game, key| {
        let picture = game.stage_image(key)?;
        let size = picture.image().size().as_vec2().to_array();
        Some((add_layer(picture, &mut layer_animations), size))
    }).filter(|images| super::materials::switch_stages(images, &state)).map(std::sync::Arc::new);
    if stages.is_none() {
        if source.cube_base {
            return None;
        }
        layer_animations.clear();
    }
    let mut layer = |picture| add_layer(picture, &mut layer_animations);
    let now = MaterialImages {
        image: Handle::default(),
        stages,
        glow: glow.map(&mut layer),
        detail: game.detail_image(source).map(&mut layer),
        specular: game.specular_layer(source).map(|(specular, params)| (layer(specular), params)),
        state,
        ..MaterialImages::default()
    };
    Some(SwitchTarget { base: independent_base(source), image, animation, layer_animations, now })
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/switches.rs"]
mod tests;
