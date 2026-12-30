use super::*;
use super::animated_materials::{Moving, MovingParts, RowSink, write_color, write_moving};
use bevy::asset::{AssetEvent, AssetId};
use bevy::ecs::message::MessageReader;
use bevy::mesh::Mesh;
use crate::lighting::actor_light::ActorLitMaterial;
use crate::world::scene::SectionSource;
use crate::effects::particle_material::ParticleMaterial;

const ROUGHNESS: f32 = 0.8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SceneLights {
    Used,
    Ignored,
}

pub(crate) fn section_standard(section: &SectionView, lights: SceneLights) -> StandardMaterial {
    let [r, g, b, a] = section.tint;
    StandardMaterial {
        base_color: Color::linear_rgba(r, g, b, a),
        base_color_texture: section.texture.clone(),
        emissive: section.emissive(),
        emissive_texture: section.glow.clone(),
        alpha_mode: section.alpha_mode,
        unlit: lights == SceneLights::Ignored,
        cull_mode: cull_for(section.two_sided),
        double_sided: section.two_sided,
        ..Default::default()
    }
}

pub(crate) fn cull_for(two_sided: bool) -> Option<Face> {
    if two_sided { None } else { Some(Face::Back) }
}

pub(crate) fn image_size(images: &Assets<Image>, image: impl Into<AssetId<Image>>) -> [f32; 2] {
    images.get(image).map_or([1.0, 1.0], |image| image.size().as_vec2().to_array())
}

#[derive(PartialEq, Eq, Hash)]
struct ActorMaterialKey {
    material: String,
    vertex_lit: bool,
}

#[derive(Resource, Default)]
pub struct ActorMaterialCache {
    spawned: FxHashMap<ActorMaterialKey, SectionMaterial>,
    followers: FxHashMap<ActorMaterialKey, SectionMaterial>,
}

#[derive(Clone, Copy)]
pub enum ActorLook {
    Spawned,
    Canvas,
    Follower,
    Fluid,
}

#[derive(SystemParam)]
pub struct ActorMaterials<'w> {
    pub(crate) materials: ResMut<'w, Assets<StandardMaterial>>,
    pub(crate) mesh_lit: ResMut<'w, Assets<MeshLitMaterial>>,
    pub(super) blended: ResMut<'w, Assets<BlendedMaterial>>,
    cache: ResMut<'w, ActorMaterialCache>,
    pub(crate) animated: ResMut<'w, AnimatedMaterials>,
}

impl ActorMaterials<'_> {
    pub(crate) fn material(&mut self, look: ActorLook, section: &SectionView) -> SectionMaterial {
        use std::collections::hash_map::Entry;
        let shared = match look {
            ActorLook::Spawned => Some(&mut self.cache.spawned),
            ActorLook::Follower => Some(&mut self.cache.followers),
            ActorLook::Canvas | ActorLook::Fluid => None,
        };
        // A switch changes the cached material in place. Keep the key of the saved section.
        let empty = if let Some(shared) = shared {
            let key = ActorMaterialKey { material: section.material_key(), vertex_lit: vertex_lit(section) };
            match shared.entry(key) {
                Entry::Occupied(entry) => return entry.get().clone(),
                Entry::Vacant(entry) => Some(entry),
            }
        } else {
            None
        };
        let current = self.animated.switched_section(section);
        let section = current.as_ref().unwrap_or(section);
        let standard = if matches!(look, ActorLook::Follower) {
            let lights = if section.no_scene_lights { SceneLights::Ignored } else { SceneLights::Used };
            StandardMaterial { perceptual_roughness: ROUGHNESS, ..section_standard(section, lights) }
        } else {
            section_standard(section, SceneLights::Ignored)
        };
        let material = if matches!(look, ActorLook::Canvas) {
            flat_material(section, standard, &mut self.materials, &mut self.blended)
        } else {
            section_material(section, standard, &mut self.materials, &mut self.mesh_lit, &mut self.blended)
        };
        self.animated.watch(&material, section, section.texture.as_ref());
        if let Some(entry) = empty {
            entry.insert(material.clone());
        }
        material
    }

    pub fn set_skin_colors(&mut self, actor: ObjectId, call: Option<usize>, colors: Vec<[u8; 4]>) {
        if colors.is_empty() {
            self.animated.skin_colors.remove(&(actor, call));
        } else {
            self.animated.skin_colors.insert((actor, call), colors);
        }
    }

    pub fn forget_spawned(&mut self) {
        self.animated.leave_map();
        self.cache.spawned.clear();
    }

    pub(super) fn forget_followers(&mut self) {
        self.cache.followers.clear();
    }
}

macro_rules! material_kinds {
    (
        sections { $($kind:ident($store:ident): $material:ty),+ $(,)? }
        relit_actors { $($relit:ident($relit_store:ident): $relit_material:ty),+ $(,)? }
    ) => {
        #[derive(Clone, PartialEq)]
        pub enum SectionMaterial {
            $($kind(Handle<$material>),)+
        }

        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub(crate) enum MaterialId {
            $($kind(AssetId<$material>),)+
            $($relit(AssetId<$relit_material>),)+
        }

        impl MaterialId {
            pub(super) fn runs_stages(self) -> bool {
                match self {
                    $(Self::$kind(_) => <$material as MovingParts>::LAYERS.is_some(),)+
                    $(Self::$relit(_) => <$relit_material as MovingParts>::LAYERS.is_some(),)+
                }
            }

            pub(super) fn moves_base(self) -> bool {
                match self {
                    $(Self::$kind(_) => <$material as MovingParts>::BASE.is_some() || <$material as MovingParts>::BASE_ROWS.is_some(),)+
                    $(Self::$relit(_) => <$relit_material as MovingParts>::BASE.is_some() || <$relit_material as MovingParts>::BASE_ROWS.is_some(),)+
                }
            }

            pub(super) fn takes_rows(self) -> bool {
                match self {
                    $(Self::$kind(_) => <$material as MovingParts>::ROWS.is_some(),)+
                    $(Self::$relit(_) => <$relit_material as MovingParts>::ROWS.is_some(),)+
                }
            }
        }

        $(impl From<AssetId<$material>> for MaterialId {
            fn from(id: AssetId<$material>) -> Self {
                Self::$kind(id)
            }
        })+
        $(impl From<AssetId<$relit_material>> for MaterialId {
            fn from(id: AssetId<$relit_material>) -> Self {
                Self::$relit(id)
            }
        })+

        impl From<&SectionMaterial> for MaterialId {
            fn from(material: &SectionMaterial) -> Self {
                match material {
                    $(SectionMaterial::$kind(handle) => Self::$kind(handle.id()),)+
                }
            }
        }

        impl SectionMaterial {
            pub(crate) fn id(&self) -> UntypedAssetId {
                match self {
                    $(Self::$kind(material) => material.id().untyped(),)+
                }
            }

            pub fn insert(&self, entity: &mut EntityCommands) {
                match self {
                    $(Self::$kind(material) => entity.insert(MeshMaterial3d(material.clone())),)+
                };
            }
        }

        #[derive(SystemParam)]
        pub(super) struct MaterialStores<'w> {
            $($store: ResMut<'w, Assets<$material>>,)+
            $($relit_store: ResMut<'w, Assets<$relit_material>>,)+
        }

        impl MaterialStores<'_> {
            pub(super) fn color(&mut self, material: MaterialId, color: Color) -> bool {
                match material {
                    $(MaterialId::$kind(id) => write_color(&mut self.$store, id, color),)+
                    $(MaterialId::$relit(id) => write_color(&mut self.$relit_store, id, color),)+
                }
            }

            pub(super) fn write(&mut self, material: MaterialId, moving: &Moving, seconds: f64, images: &Assets<Image>, row: Option<RowSink<'_>>) -> bool {
                match material {
                    $(MaterialId::$kind(id) => write_moving(&mut self.$store, id, moving, seconds, images, row),)+
                    $(MaterialId::$relit(id) => write_moving(&mut self.$relit_store, id, moving, seconds, images, row),)+
                }
            }
        }

        #[derive(SystemParam)]
        pub(super) struct MaterialEvents<'w, 's> {
            $($store: MessageReader<'w, 's, AssetEvent<$material>>,)+
            $($relit_store: MessageReader<'w, 's, AssetEvent<$relit_material>>,)+
        }

        impl MaterialEvents<'_, '_> {
            pub(super) fn each_removed(&mut self, mut removed: impl FnMut(MaterialId)) {
                $(for event in self.$store.read() {
                    if let AssetEvent::Removed { id } = event {
                        removed(MaterialId::$kind(*id));
                    }
                })+
                $(for event in self.$relit_store.read() {
                    if let AssetEvent::Removed { id } = event {
                        removed(MaterialId::$relit(*id));
                    }
                })+
            }
        }
    };
}

material_kinds! {
    sections {
        Standard(standard): StandardMaterial,
        SkyStandard(sky_standard): SkyStandardMaterial,
        Blended(blended): BlendedMaterial,
        Terrain(terrain_layers): TerrainLayerMaterial,
        TerrainPass(terrain_passes): TerrainMaterial,
        Lightmapped(lightmapped): LightmappedMaterial,
        MeshLit(mesh_lit): MeshLitMaterial,
        Particle(particles): ParticleMaterial,
    }
    relit_actors {
        ActorLit(actor_lit): ActorLitMaterial,
    }
}

pub fn vertex_lit(section: &SectionView) -> bool {
    section.no_scene_lights && !section.fullbright && section.skin.is_none()
}

// A dropped pickup can acquire vertex colours, glow and distance fade only after play starts.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn warm_pickups(
    mut commands: Commands,
    settings: Option<Res<Settings>>,
    hold: Res<crate::gpu::compiling::LoadHold>,
    mut proxies: bevy::ecs::system::Local<crate::gpu::compiling::LoadProxies>,
    mut fading: bevy::ecs::system::Local<(bool, crate::gpu::compiling::LoadProxies)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<MeshLitMaterial>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut blended: ResMut<Assets<BlendedMaterial>>,
) {
    use crate::gpu::compiling::PROXY_FADE;
    use p2_assets::{Blending, RenderState};
    use crate::world::scene::MaterialImages;
    use crate::lighting::actor_light::ATTRIBUTE_ZONE_TINT;
    let fades = hold.fades(settings.as_deref());
    let (faded, fade_proxies) = &mut *fading;
    if std::mem::replace(faded, fades) != fades {
        fade_proxies.clear(&mut commands);
    }
    let missing = proxies.needed(&mut commands, hold.0);
    if !fade_proxies.needed(&mut commands, hold.0) {
        return;
    }
    let section = SectionView::textured(Handle::default(), None);
    let mut plain = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
    plain.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]]);
    plain.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]]);
    plain.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]]);
    let lit = |alpha_mode| {
        let base = StandardMaterial { alpha_mode, ..section_standard(&section, SceneLights::Ignored) };
        MeshLitMaterial { base: section.layers.lit(base), extension: DynamicLit::new(&section.layers) }
    };
    let glow = plain.clone().with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]]).with_inserted_attribute(ATTRIBUTE_ZONE_TINT, vec![[0.0f32; 4]]);
    let glowing = fade_proxies.add(&mut commands, &mut meshes, glow, materials.add(lit(AlphaMode::Mask(0.5))));
    if !missing && !fades {
        return;
    }
    let opaque = standard.add(StandardMaterial { unlit: true, ..Default::default() });
    if fades {
        let entity = fade_proxies.add(&mut commands, &mut meshes, plain.clone(), opaque.clone());
        for entity in [glowing, entity] {
            commands.entity(entity).insert(PROXY_FADE);
        }
    }
    if !missing {
        return;
    }
    proxies.add(&mut commands, &mut meshes, plain.clone(), opaque);
    let hud = RenderState { blending: Some(Blending::Modulate), darken: true, ..Default::default() };
    let world = RenderState { blending: Some(Blending::Additive), two_sided: true, ..Default::default() };
    for (state, layer) in [(hud, Some(crate::world::components::HUD_PROXY_LAYER)), (world, None)] {
        let effect = SectionView::textured(Handle::default(), Some(MaterialImages { state, ..Default::default() }));
        let base = section_standard(&effect, SceneLights::Ignored);
        let material = blended.add(BlendedMaterial { base: effect.layers.lit(base), extension: OpaqueDecals::new(&effect.layers) });
        let entity = proxies.add(&mut commands, &mut meshes, plain.clone(), material);
        if let Some(layer) = layer {
            commands.entity(entity).insert(RenderLayers::layer(layer));
        }
    }
    for (alpha_mode, colored) in [(AlphaMode::Opaque, false), (AlphaMode::Premultiplied, false), (AlphaMode::Opaque, true), (AlphaMode::Mask(0.5), false)] {
        let mut mesh = plain.clone();
        if colored {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]]);
        }
        if alpha_mode == AlphaMode::Premultiplied {
            for double_sided in [false, true] {
                let mut effect = StandardMaterial { alpha_mode, unlit: true, double_sided, ..Default::default() };
                if double_sided {
                    effect.cull_mode = None;
                }
                proxies.add(&mut commands, &mut meshes, mesh.clone(), standard.add(effect));
            }
        }
        proxies.add(&mut commands, &mut meshes, mesh, materials.add(lit(alpha_mode)));
    }
}

fn section_material(
    section: &SectionView,
    standard: StandardMaterial,
    materials: &mut Assets<StandardMaterial>,
    mesh_lit: &mut Assets<MeshLitMaterial>,
    blended: &mut Assets<BlendedMaterial>,
) -> SectionMaterial {
    if vertex_lit(section) {
        SectionMaterial::MeshLit(mesh_lit.add(MeshLitMaterial { base: section.layers.lit(standard), extension: DynamicLit::new(&section.layers) }))
    } else {
        flat_material(section, standard, materials, blended)
    }
}

fn needs_layers(section: &SectionView) -> bool {
    let layers = &section.layers;
    layers.params.switchable()
        || layers.params.decoration.enabled != 0
        || section.glow.is_some()
        || layers.detail.is_some()
        || layers.specular.is_some()
        || layers.flat_specular.is_some()
        || layers.stages.is_some()
        || layers.premultiplied
        || layers.params.blend_cutoff > 0.0
        || layers.params.blend.x != 0.0
        || layers.pass != Default::default()
}

pub(crate) fn flat_material(section: &SectionView, standard: StandardMaterial, materials: &mut Assets<StandardMaterial>, blended: &mut Assets<BlendedMaterial>) -> SectionMaterial {
    if needs_layers(section) {
        SectionMaterial::Blended(blended.add(BlendedMaterial { base: section.layers.lit(standard), extension: OpaqueDecals::new(&section.layers) }))
    } else {
        SectionMaterial::Standard(materials.add(standard))
    }
}

#[derive(SystemParam)]
pub(super) struct SectionMaterials<'w> {
    grey: Res<'w, MissingTextureMaterial>,
    pub(super) actors: ActorMaterials<'w>,
    sky_standard: ResMut<'w, Assets<SkyStandardMaterial>>,
    pub(super) terrain_layers: ResMut<'w, Assets<TerrainLayerMaterial>>,
    terrain_passes: ResMut<'w, Assets<TerrainMaterial>>,
    pub(super) lightmapped: ResMut<'w, Assets<LightmappedMaterial>>,
}

pub(super) fn scene_section_material(
    section: &SectionView,
    center: Vec3,
    sky: Option<(Vec3, Quat)>,
    stores: &mut SectionMaterials,
    cache: &mut FxHashMap<(bool, bool, String), SectionMaterial>,
) -> SectionMaterial {
    let Some(texture) = &section.texture else { return SectionMaterial::Standard(stores.grey.0.clone()) };
    let vertex_lit = vertex_lit(section);
    let in_sky = sky.is_some();
    let key = (vertex_lit, in_sky, section.material_key());
    if let Some(material) = cache.get(&key) {
        return material.clone();
    }
    let current = stores.actors.animated.switched_section(section);
    let section = current.as_ref().unwrap_or(section);
    let lights = if section.no_scene_lights && section.lightmap.is_none() { SceneLights::Ignored } else { SceneLights::Used };
    let standard = StandardMaterial {
        perceptual_roughness: ROUGHNESS,
        reflectance: if section.lightmap.is_some() { 0.0 } else { 0.5 },
        lightmap_exposure: MODULATE_2X / Exposure::default().exposure(),
        ..section_standard(section, lights)
    };
    let material = if !section.terrain.is_empty() {
        let base = StandardMaterial { base_color_texture: None, ..standard };
        SectionMaterial::TerrainPass(stores.terrain_passes.add(TerrainMaterial { base, extension: sky.into_iter().fold(TerrainLayers::new(&section.terrain, center), TerrainLayers::in_sky) }))
    } else if let Some(alpha_map) = &section.alpha_map {
        let extension = TerrainLayer { sky: in_sky, ..TerrainLayer::new(alpha_map.clone(), &section.layers) };
        SectionMaterial::Terrain(stores.terrain_layers.add(TerrainLayerMaterial { base: section.layers.lit(standard), extension }))
    } else if section.lightmap.is_some() || (section.source == SectionSource::LevelBsp && section.fullbright) {
        SectionMaterial::Lightmapped(stores.lightmapped.add(LightmappedMaterial { base: section.layers.lit(standard), extension: BakedLight { sky: in_sky, ..BakedLight::new(&section.layers) } }))
    } else if vertex_lit {
        SectionMaterial::MeshLit(stores.actors.mesh_lit.add(MeshLitMaterial { base: section.layers.lit(standard), extension: DynamicLit { sky: in_sky, ..DynamicLit::new(&section.layers) } }))
    } else if section.alpha_mode == AlphaMode::Blend || needs_layers(section) {
        SectionMaterial::Blended(stores.actors.blended.add(BlendedMaterial { base: section.layers.lit(standard), extension: OpaqueDecals { sky: in_sky, ..OpaqueDecals::new(&section.layers) } }))
    } else if in_sky {
        SectionMaterial::SkyStandard(stores.sky_standard.add(SkyStandardMaterial { base: standard, extension: SkyStandard {} }))
    } else {
        SectionMaterial::Standard(stores.actors.materials.add(standard))
    };
    stores.actors.animated.watch(&material, section, Some(texture));
    cache.insert(key, material.clone());
    material
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/materials/warm_tests.rs"]
mod warm_tests;
