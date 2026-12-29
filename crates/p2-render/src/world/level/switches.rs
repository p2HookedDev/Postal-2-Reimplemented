use std::collections::{HashMap, HashSet};

use bevy::asset::{AssetId, Assets, Handle};
use bevy::ecs::prelude::{Commands, Resource};
use bevy::image::Image;
use p2_assets::MaterialClass;
use p2_bevy_assets::TextureDecode;
use p2_bevy_assets::library::{Game, ImageAnimation, Picture, SourceLayers, export_reference};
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

#[derive(Resource, Default)]
pub struct MaterialSwitches {
    images: FxHashMap<Export, Vec<SwitchImage>>,
    targets: FxHashMap<Choice, Option<SwitchTarget>>,
    selected: FxHashMap<Export, Option<Export>>,
    fallbacks: FxHashMap<Export, Option<Export>>,
    shown: FxHashMap<Export, Option<Choice>>,
}

impl Extend<((PackageId, usize), SwitchImage)> for MaterialSwitches {
    fn extend<I: IntoIterator<Item = ((PackageId, usize), SwitchImage)>>(&mut self, switches: I) {
        for (switch, image) in switches {
            self.images.entry(switch).or_default().push(image);
        }
    }
}

struct SwitchTarget {
    image: Image,
    animation: Option<ImageAnimation>,
    layer_animations: Vec<(AssetId<Image>, Option<ImageAnimation>)>,
    now: MaterialImages,
}

pub fn switch_materials(game: &mut Game, switches: &mut MaterialSwitches, images: &mut Assets<Image>, commands: &mut Commands, changes: Vec<(String, Option<String>)>) {
    if switches.images.is_empty() {
        return;
    }
    let MaterialSwitches { images: surfaces, targets, selected, fallbacks, shown } = switches;
    let mut changed = false;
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
    for (&switch, surfaces) in surfaces {
        let shown = shown.entry(switch).or_insert_with(|| followed(game, fallbacks, switch, |game, at| game.saved_switch_target(at.0, at.1)));
        let choice = followed(game, fallbacks, switch, |game, at| *selected.entry(at).or_insert_with(|| game.saved_switch_target(at.0, at.1)));
        let Some(drawn_choice) = choice.filter(|_| choice != *shown) else { continue };
        for surface in surfaces {
            let target = targets.entry(drawn_choice).or_insert_with(|| switch_target(game, images, drawn_choice));
            let Some(SwitchTarget { image, now, animation, layer_animations }) = target else { continue };
            let Some(mut drawn) = images.get_mut(surface.image) else { continue };
            *drawn = image.clone();
            *shown = choice;
            switched.insert(surface.image);
            let moving = animation.is_some();
            animations.push((surface.image, animation.take()));
            if surface.whole {
                animations.append(layer_animations);
                let was = MaterialImages { state: std::mem::replace(&mut surface.shown, now.state.clone()), ..now.clone() };
                let (was, now) = (SectionView::textured(Handle::default(), Some(was)), SectionView::textured(Handle::default(), Some(now.clone())));
                looks.insert(surface.image, SwitchedLook { was, now });
            }
            if moving {
                targets.remove(&drawn_choice);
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

fn switch_target(game: &mut Game, images: &mut Assets<Image>, choice: Choice) -> Option<SwitchTarget> {
    let (source, state) = match choice {
        Choice::Material((package, export)) => game.material_source(package, export_reference(export))?,
        Choice::Cleared((package, switch)) => game.cleared_switch_source(package, switch)?,
        Choice::DefaultMaterial(package) => game.material_source(package, 0)?,
    };
    let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep)?;
    let (mut image, animation) = picture.into_parts();
    // Force a full mip upload. WGPU still gives the allocated texture COPY_DST for later animation.
    image.texture_descriptor.usage.remove(bevy::render::render_resource::TextureUsages::COPY_DST);
    let glow = glow.map(|glow| images.add(glow));
    let mut layer_animations = Vec::new();
    let mut add_layer = |picture: Picture| {
        let (image, animation) = picture.into_parts();
        let handle = images.add(image);
        if animation.is_some() {
            layer_animations.push((handle.id(), animation));
        }
        handle
    };
    let now = MaterialImages {
        image: Handle::default(),
        glow,
        detail: game.detail_image(source).map(&mut add_layer),
        specular: game.specular_layer(source).map(|(specular, params)| (add_layer(specular), params)),
        state,
        ..MaterialImages::default()
    };
    Some(SwitchTarget { image, animation, layer_animations, now })
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/switches.rs"]
mod tests;
