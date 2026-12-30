use super::*;
use std::borrow::Cow;
use std::collections::HashSet;
use crate::world::level_collision::FixedCut;
use bevy::asset::AssetId;
use crate::lighting::actor_light::{ActorLitMaterial, HardwareLighting};

#[derive(Clone)]
pub(crate) struct SwitchedLook {
    pub(crate) was: SectionView,
    pub(crate) now: SectionView,
}

impl FixedCut {
    pub(crate) fn live(&self, animated: &AnimatedMaterials) -> Cow<'_, Self> {
        let Some(key) = &self.switch else { return Cow::Borrowed(self) };
        let Some(look) = animated.switched.get(&key.base.id()) else { return Cow::Borrowed(self) };
        let was = look.was.under_skin(key.skin);
        let mut now = look.now.under_skin(key.skin).into_owned();
        now.alpha_mode = surface_alpha_mode(key.mode, was.alpha_mode, now.alpha_mode);
        now.texture = Some(key.base.clone());
        now.layers.params.mark_switchable();
        let Some(mut cut) = now.caster_cut() else { return Cow::Borrowed(self) };
        cut.switch.clone_from(&self.switch);
        Cow::Owned(cut)
    }
}

impl AnimatedMaterials {
    pub(crate) fn switched_section(&self, section: &SectionView) -> Option<SectionView> {
        let look = self.switched.get(&section.texture.as_ref()?.id())?;
        let [was, now] = [&look.was, &look.now].map(|look| look.under_skin(section.layers.skin_color));
        let mut current = section.clone();
        current.alpha_mode = surface_alpha_mode(section.alpha_mode, was.alpha_mode, now.alpha_mode);
        current.two_sided = surface_two_sided(section.two_sided, was.two_sided, now.two_sided);
        current.tint = now.tint;
        current.glow.clone_from(&now.glow);
        current.uv.clone_from(&now.uv);
        current.layers.clone_from(&now.layers);
        current.layers.params.decoration = section.layers.params.decoration;
        current.layers.params.mark_switchable();
        Some(current)
    }
}

pub(super) fn surface_alpha_mode(drawn: AlphaMode, was: AlphaMode, now: AlphaMode) -> AlphaMode {
    let plain = |mode: AlphaMode| if mode == AlphaMode::Premultiplied { AlphaMode::Blend } else { mode };
    if plain(drawn) == plain(was) { now } else { drawn }
}

#[expect(clippy::fn_params_excessive_bools, reason = "three states of one surface side flag")]
pub(super) fn surface_two_sided(drawn: bool, was: bool, now: bool) -> bool {
    now || (drawn && !was)
}

pub(crate) fn restyle_switched(world: &mut bevy::ecs::world::World, looks: &HashMap<AssetId<Image>, SwitchedLook>) {
    let mut animated = world.get_resource_mut::<AnimatedMaterials>().map(|mut held| std::mem::take(&mut *held)).unwrap_or_default();
    let mut restyled = restyle::<StandardMaterial>(world, looks, &animated, |m| m, |m| m, |_, _| {}, MaterialId::Standard);
    restyled.extend(restyle::<SkyStandardMaterial>(world, looks, &animated, |m| &m.base, |m| &mut m.base, |_, _| {}, MaterialId::SkyStandard));
    // The binding systems can skip existing materials, so a restyle must keep their live handles.
    macro_rules! layered {
        ($kind:ident, $material:ty, $extension:ident) => {
            restyled.extend(restyle::<$material>(
                world,
                looks,
                &animated,
                |m| &m.base,
                |m| &mut m.base,
                |m, layers| {
                    m.base = layers.lit(m.base.clone());
                    let params = ShaderLayers { decoration: m.extension.layers.decoration, ..layers.params };
                    m.extension = $extension { layers: params, moving: None, ..m.extension.clone() }.with_images(layers);
                },
                MaterialId::$kind,
            ));
        };
    }
    layered!(Lightmapped, LightmappedMaterial, BakedLight);
    layered!(MeshLit, MeshLitMaterial, DynamicLit);
    layered!(Blended, BlendedMaterial, OpaqueDecals);
    layered!(ActorLit, ActorLitMaterial, HardwareLighting);
    let Some(mut held) = world.get_resource_mut::<AnimatedMaterials>() else { return };
    animated.switch_revision = animated.switch_revision.wrapping_add(1);
    for (&image, look) in looks {
        animated.switched.entry(image).and_modify(|held| held.now.clone_from(&look.now)).or_insert_with(|| look.clone());
    }
    for (material, image) in restyled {
        let Some(SwitchedLook { now, .. }) = looks.get(&image.id()) else { continue };
        let now = now.under_skin(animated.skin(material));
        animated.forget(material);
        animated.watch(material, &now, Some(&image));
    }
    *held = animated;
}

fn restyle<M: bevy::pbr::Material>(
    world: &mut bevy::ecs::world::World,
    looks: &HashMap<AssetId<Image>, SwitchedLook>,
    animated: &AnimatedMaterials,
    base: impl Fn(&M) -> &StandardMaterial,
    base_mut: impl Fn(&mut M) -> &mut StandardMaterial,
    layered: impl Fn(&mut M, &Layers),
    wrap: impl Fn(AssetId<M>) -> MaterialId,
) -> Vec<(MaterialId, Handle<Image>)> {
    let Some(mut store) = world.get_resource_mut::<Assets<M>>() else { return Vec::new() };
    let drawing: Vec<_> = store
        .iter()
        .filter_map(|(id, material)| {
            let image = base(material).base_color_texture.as_ref().or_else(|| animated.stage_base(wrap(id)))?;
            looks.contains_key(&image.id()).then(|| (id, image.clone()))
        })
        .collect();
    let mut restyled = Vec::new();
    let mut alpha_changes = HashSet::new();
    for (id, image) in drawing {
        let Some(look) = looks.get(&image.id()) else { continue };
        let Some(mut material) = store.get_mut(id) else { continue };
        let material = &mut *material;
        let skin = animated.skin(wrap(id));
        let [was, now] = [&look.was, &look.now].map(|look| look.under_skin(skin));
        let drawn = base_mut(material);
        let alpha = surface_alpha_mode(drawn.alpha_mode, was.alpha_mode, now.alpha_mode);
        if drawn.alpha_mode != alpha {
            drawn.alpha_mode = alpha;
            alpha_changes.insert(id);
        }
        drawn.double_sided = surface_two_sided(drawn.double_sided, was.two_sided, now.two_sided);
        drawn.cull_mode = cull_for(drawn.double_sided);
        let [r, g, b, a] = now.tint;
        drawn.base_color = Color::linear_rgba(r, g, b, a);
        drawn.emissive = now.emissive();
        drawn.emissive_texture.clone_from(&now.glow);
        drawn.uv_transform = Affine2::IDENTITY;
        drawn.base_color_texture = Some(image.clone());
        layered(material, &now.layers);
        restyled.push((wrap(id), image));
    }
    // The handle survives a switch, so sun_casters needs a change tick on each affected draw.
    if !alpha_changes.is_empty() {
        for mut draw in world.query::<&mut MeshMaterial3d<M>>().iter_mut(world) {
            if alpha_changes.contains(&draw.0.id()) {
                draw.set_changed();
            }
        }
    }
    restyled
}

pub(crate) fn rebind_materials(world: &mut bevy::ecs::world::World, images: &HashSet<AssetId<Image>>) {
    use crate::effects::particle_material::ParticleMaterial;

    let changed = |texture: &Option<Handle<Image>>| texture.as_ref().is_some_and(|texture| images.contains(&texture.id()));
    let base = |m: &StandardMaterial| changed(&m.base_color_texture) || changed(&m.emissive_texture);
    touch_drawing::<StandardMaterial>(world, base);
    touch_drawing::<SkyStandardMaterial>(world, |m| base(&m.base));
    touch_drawing::<ParticleMaterial>(world, |m| images.contains(&m.texture.id()));
    touch_drawing::<TerrainMaterial>(world, |m| {
        let t = &m.extension;
        base(&m.base) || [&t.texture_0, &t.texture_1, &t.texture_2, &t.texture_3, &t.texture_4, &t.texture_5, &t.texture_6, &t.texture_7].into_iter().any(changed)
    });

    macro_rules! layered {
        ($material:ty) => {
            touch_drawing::<$material>(world, |m| {
                let t = &m.extension;
                base(&m.base) || [&t.detail, &t.flat_specular].into_iter().chain(t.stage_images()).any(changed)
            });
        };
    }
    layered!(MeshLitMaterial);
    layered!(LightmappedMaterial);
    layered!(ActorLitMaterial);
    layered!(BlendedMaterial);
    layered!(TerrainLayerMaterial);
}

fn touch_drawing<M: bevy::asset::Asset>(world: &mut bevy::ecs::world::World, uses_image: impl Fn(&M) -> bool) {
    let Some(mut store) = world.get_resource_mut::<Assets<M>>() else { return };
    let drawing: Vec<_> = store.iter().filter(|(_, material)| uses_image(material)).map(|(id, _)| id).collect();
    for id in drawing {
        if let Some(material) = store.get_mut(id) {
            material.into_inner();
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/restyle.rs"]
mod tests;
