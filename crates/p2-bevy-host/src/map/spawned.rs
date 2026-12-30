use super::*;
use super::scene::{AnimationPackages, AnimationReads, VmAnimations};
use indexmap::IndexMap;
use rustc_hash::FxBuildHasher;
use p2_render::effects::animated_images::AnimatedImages;
use p2_render::effects::decal_tag;
use p2_render::lighting::actor_light::LightPick;
use p2_render::world::components::StaticMeshLod;
use p2_render::world::view::NoSunCast;
use p2_render::world::level::{SwitchImage, switched_images};
use bevy::asset::RenderAssetUsages;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::math::Affine3A;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::panic::{AssertUnwindSafe, catch_unwind};

type Builds<K, T> = IndexMap<K, T, FxBuildHasher>;

const STATIC_MESH_CLASS: &str = "StaticMesh";
const STATIC_INSTANCE_CLASS: &str = "StaticMeshInstance";
const MODEL_TAKE_IN_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

#[expect(clippy::large_enum_variant, reason = "one per mesh in the spawn cache, never moved in bulk")]
pub(super) enum SpawnModel {
    Static { mesh: Arc<StaticMesh>, sections: Vec<SectionView> },
    Skeletal { mesh: Arc<SkeletalMesh>, sections: Vec<SectionView>, animated: AnimatedMesh },
    Vertex(Arc<VertexModel>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ModelKey {
    Static { path: String, skins: Vec<Option<SkinMaterial>> },
    Skeletal { path: String, skins: Vec<Option<SkinMaterial>> },
}

pub(super) fn static_model_key(path: &str, skins: &[Option<SkinMaterial>]) -> ModelKey {
    ModelKey::Static { path: path.to_owned(), skins: skins.to_vec() }
}

pub(super) fn take_skin_colors(skins: &mut [Option<SkinMaterial>]) -> Vec<[u8; 4]> {
    let mut colors = Vec::new();
    for (slot, skin) in skins.iter_mut().enumerate() {
        if let Some(color) = skin.as_mut().and_then(SkinMaterial::take_color) {
            colors.resize(slot + 1, [255; 4]);
            colors[slot] = color;
        }
    }
    colors
}

#[derive(PartialEq)]
struct PaintedModel {
    model: ModelKey,
    unlit: bool,
    unshadowed: bool,
    sources: Option<(LightPick, Option<String>)>,
    only_from: Option<Vec<u8>>,
    lod: Option<(Arc<[(f32, usize)]>, Vec<String>)>,
}

#[derive(Resource, Default)]
pub struct SpawnedActors {
    painted: FxHashMap<ObjectId, PaintedModel>,
    replacement_colors: FxHashMap<ObjectId, Vec<[u8; 4]>>,
    pub(super) spawn_models: HashMap<ModelKey, Option<SpawnModel>>,
    pub(super) spawn_builds: Builds<ModelKey, ModelBuild>,
    pub(super) texture_builds: Builds<String, TextureBuild>,
    spawn_waiting: Vec<SpawnedActor>,
    pub(super) actor_textures: FxHashMap<String, Option<ActorTexture>>,
}

impl SpawnedActors {
    fn update_colors(&mut self, event: &mut crate::play::Spawned) -> Option<Vec<[u8; 4]>> {
        let actor = event.actor;
        let skins = match (&mut event.mesh, &mut event.skeletal) {
            (Some(mesh), _) => &mut mesh.skins,
            (None, Some(mesh)) => &mut mesh.skins,
            (None, None) if !event.restyled => return None,
            (None, None) => return self.painted.remove(&actor).map(|_| Vec::new()),
        };
        let colors = take_skin_colors(skins);
        if colors.is_empty() {
            return self.painted.remove(&actor).map(|_| colors);
        }
        let current = match (&event.mesh, &event.skeletal) {
            (Some(mesh), _) => PaintedModel {
                model: static_model_key(&mesh.static_mesh, &mesh.skins),
                unlit: mesh.lighting.unlit,
                unshadowed: mesh.unshadowed(),
                only_from: mesh.only_from.clone(),
                sources: (!mesh.lighting.unlit).then(|| (mesh.pick, mesh.instance.clone())),
                lod: mesh.lod.clone(),
            },
            (None, Some(mesh)) => PaintedModel {
                model: ModelKey::Skeletal { path: mesh.mesh.clone(), skins: mesh.skins.clone() },
                unlit: mesh.lighting.unlit,
                unshadowed: false,
                sources: None,
                only_from: None,
                lod: None,
            },
            (None, None) => return None,
        };
        if event.restyled && self.painted.get(&actor) == Some(&current) {
            event.restyled = false;
            event.mesh = None;
            event.skeletal = None;
            event.sprite = None;
            event.corona = None;
        } else {
            self.painted.insert(actor, current);
        }
        Some(colors)
    }

    fn prepare_looks(&mut self, world: &PlayWorld, spawned: &mut Vec<crate::play::Spawned>, materials: &mut ActorMaterials) -> FxHashSet<ObjectId> {
        self.painted.retain(|&actor, _| {
            let keep = !world.is_gone(actor);
            if !keep {
                materials.set_skin_colors(actor, None, Vec::new());
            }
            keep
        });
        let mut restyled = latest_actor_looks(spawned);
        for event in &mut *spawned {
            let actor = event.actor;
            let colors = self.update_colors(event);
            if event.restyled {
                if event.mesh.as_ref().is_some_and(|mesh| !mesh.movable) && event.sprite.is_none() && event.corona.is_none() {
                    self.replacement_colors.insert(actor, colors.unwrap_or_default());
                    continue;
                }
                if self.replacement_colors.remove(&actor).is_some() && colors.is_none() {
                    materials.set_skin_colors(actor, None, Vec::new());
                }
            }
            if let Some(colors) = colors {
                if let Some(pending) = self.replacement_colors.get_mut(&actor) {
                    *pending = colors;
                } else {
                    materials.set_skin_colors(actor, None, colors);
                }
                if !event.restyled {
                    restyled.remove(&actor);
                }
            }
        }
        self.replacement_colors.retain(|&actor, _| {
            if !world.is_gone(actor) {
                return true;
            }
            restyled.insert(actor);
            materials.set_skin_colors(actor, None, Vec::new());
            false
        });
        spawned.retain(|event| event.mesh.is_some() || event.skeletal.is_some() || event.sprite.is_some() || event.corona.is_some() || event.emitter.is_some());
        restyled
    }

    fn ready_replacements(&mut self, waiting: &[SpawnedActor], materials: &mut ActorMaterials) -> FxHashSet<ObjectId> {
        let mut ready: FxHashSet<_> = self.replacement_colors.keys().copied().collect();
        if !ready.is_empty() {
            for model in waiting {
                if ready.contains(&model.actor) && !self.spawn_models.contains_key(&model.key) {
                    ready.remove(&model.actor);
                }
            }
            for &actor in &ready {
                if let Some(colors) = self.replacement_colors.remove(&actor) {
                    materials.set_skin_colors(actor, None, colors);
                }
            }
        }
        ready
    }

    fn retire_models(&mut self, restyled: &FxHashSet<ObjectId>) {
        self.spawn_waiting.retain(|waiting| !restyled.contains(&waiting.actor));
    }

    pub fn building(&self) -> bool {
        self.spawn_builds.values().any(|build| !build.task.is_finished()) || self.texture_builds.values().any(|build| !build.task.is_finished())
    }

    pub fn pending(&self) -> usize {
        self.spawn_builds.len() + self.texture_builds.len() + self.spawn_waiting.len()
    }

    pub(super) fn texture(&self, path: &str) -> Option<ActorTexture> {
        let found = self.actor_textures.get(path).cloned().flatten();
        if found.is_none() {
            bevy::log::warn_once!("actor texture {path} not loaded: the sprites and coronas drawn with it are skipped");
        }
        found
    }
}

pub(super) fn count_pending(spawned: Res<SpawnedActors>, particles: Res<Particles>, pending: Option<ResMut<crate::play::SpawnsPending>>) {
    if let Some(mut pending) = pending {
        pending.set_if_neq(crate::play::SpawnsPending(spawned.pending() + particles.waiting_sprites.len() + particles.waiting_coronas.len()));
    }
}

pub(super) struct TextureBuild {
    image: Handle<Image>,
    task: Task<std::thread::Result<(Game, PendingAssets, Option<ActorTexture>)>>,
}

impl TextureBuild {
    fn start(game: &Game, assets: &AssetStores, path: &str) -> Self {
        let image = assets.images.get_handle_provider().reserve_handle().typed::<Image>();
        let (reserved, read_path) = (image.clone(), path.to_owned());
        let task = build_in_background(game, assets, move |built, pending| ActorTexture::read(built, &read_path, |read| pending.add_picture_as(reserved, read)));
        Self { image, task }
    }
}

fn build_in_background<T: Send + 'static>(game: &Game, assets: &AssetStores, job: impl FnOnce(&mut Game, &mut PendingAssets) -> T + Send + 'static) -> Task<std::thread::Result<(Game, PendingAssets, T)>> {
    let (mut built, mut pending) = (game.clone(), PendingAssets::new(&assets.meshes, &assets.images, &assets.bindposes));
    AsyncComputeTaskPool::get().spawn(async move {
        catch_unwind(AssertUnwindSafe(move || {
            let made = job(&mut built, &mut pending);
            (built, pending, made)
        }))
    })
}

fn take_in<T>(task: Task<std::thread::Result<(Game, PendingAssets, T)>>, game: &mut Game, assets: &mut AssetStores) -> Option<(Game, T)> {
    let (built, pending, made) = block_on(task).ok()?;
    pending.insert(&mut assets.meshes, &mut assets.images, &mut assets.bindposes, &mut assets.animated);
    game.adopt(&built);
    Some((built, made))
}

pub(super) fn actor_image(cache: &FxHashMap<String, Option<ActorTexture>>, builds: &mut Builds<String, TextureBuild>, game: &Game, assets: &AssetStores, path: &str) -> Option<Handle<Image>> {
    if let Some(found) = cache.get(path) {
        return found.as_ref().map(|texture| texture.image.clone());
    }
    if let Some(build) = builds.get(path) {
        return Some(build.image.clone());
    }
    let build = TextureBuild::start(game, assets, path);
    let image = build.image.clone();
    builds.insert(path.to_owned(), build);
    Some(image)
}

pub(super) fn build_static_model<S: SceneAssets>(game: &mut Game, t: &mut S, cache: &MaterialCache, path: &str, skins: &[Option<SkinMaterial>]) -> Option<SpawnModel> {
    let (mesh_id, mesh_export) = game.export_by_path_of_class(path, STATIC_MESH_CLASS)?;
    let (mesh, materials) = {
        let (pkg, file) = game.data(mesh_id);
        let export = &pkg.exports[mesh_export];
        (read_static_mesh(pkg, file, export).ok()?, read_static_mesh_materials(pkg, file, export).unwrap_or_default())
    };
    let sections = sections_of_static_mesh(&mesh, t, SectionChunks::Whole, |t, i| {
        cache.skin_at(game, t, skins, i).or_else(|| cache.images(game, t, mesh_id, materials.get(i).copied().unwrap_or(0)))
    });
    Some(SpawnModel::Static { mesh: Arc::new(mesh), sections })
}

pub(super) fn keep_static_meshes(meshes: &mut Assets<Mesh>, model: Option<&SpawnModel>) {
    let Some(SpawnModel::Static { sections, .. }) = model else { return };
    keep_sections_for_relighting(meshes, sections);
}

pub(super) fn build_skeletal_model<S: SceneAssets>(
    game: &mut Game,
    t: &mut S,
    materials: &MaterialCache,
    vm_animations: &VmAnimations,
    animations: &mut AnimationReads,
    path: &str,
    skins: &[Option<SkinMaterial>],
) -> Option<SpawnModel> {
    let Some((mesh, mesh_id, sections, handles)) = skeletal_sections(game, t, materials, path, skins) else {
        return vertex_model(game, t, materials, path, skins).map(|model| SpawnModel::Vertex(Arc::new(model)));
    };
    let mesh = Arc::new(mesh);
    let animated = vm_animations.animate(animations, game, mesh_id, handles, &mesh, &[IDLE_ANIMATION]);
    Some(SpawnModel::Skeletal { mesh, sections, animated })
}


fn followed_actor((follow, bone): (Option<&FollowActor>, Option<&FollowBone>)) -> Option<ObjectId> {
    follow.map(|f| f.actor).or(bone.map(|b| b.actor))
}

fn projector_mesh_tag((follow, bone): (Option<&FollowActor>, Option<&FollowBone>), attached: &FxHashSet<ObjectId>, movers: &FxHashSet<ObjectId>) -> u32 {
    let Some(actor) = followed_actor((follow, bone)).filter(|actor| attached.contains(actor)) else { return decal_tag::NO_PROJECTORS };
    let static_mesh = if follow.is_some_and(|f| f.skeletal.is_none()) { decal_tag::STATIC_MESH } else { 0 };
    let mover = if movers.contains(&actor) { decal_tag::MOVER } else { 0 };
    decal_tag::ATTACHED | static_mesh | mover
}

pub(super) struct MoverDecal {
    mover: ObjectId,
    on_mover: Affine3A,
}

impl MoverDecal {
    fn new(mover: ObjectId, mover_pose: Transform, decal: Transform) -> Self {
        Self { mover, on_mover: mover_pose.compute_affine().inverse() * decal.compute_affine() }
    }

    fn place(&self, mover_pose: Transform) -> Transform {
        Transform::from_matrix(Mat4::from(mover_pose.compute_affine() * self.on_mover))
    }
}

fn mover_pose(origin: Vec3, location: p2_math::Vector, rotation: p2_math::Rotator) -> Transform {
    Transform::from_translation(origin) * unreal_transform(location, rotation, p2_math::Vector::new(1.0, 1.0, 1.0), p2_math::Vector::ZERO)
}

pub(super) struct SpawnedActor {
    key: ModelKey,
    actor: ObjectId,
    draw: SpawnedDraw,
    lod: Option<StaticMeshLod>,
}

enum SpawnedDraw {
    Static(MeshActor),
    Skeletal(SkeletalActor),
}

impl SpawnedActor {
    fn new(actor: ObjectId, mesh: Option<MeshActor>, skeletal: Option<SkeletalActor>) -> Vec<Self> {
        match (mesh, skeletal) {
            (Some(mut a), _) => {
                let lod = a.lod.take();
                let model = |a: MeshActor, lod| Self { key: static_model_key(&a.static_mesh, &a.skins), actor, draw: SpawnedDraw::Static(a), lod };
                let Some((entries, meshes)) = lod else { return vec![model(a, None)] };
                let level = |level| Some(StaticMeshLod { entries: Arc::clone(&entries), level });
                let mut models: Vec<Self> = meshes.into_iter().enumerate().map(|(index, path)| model(MeshActor { static_mesh: path, ..a.clone() }, level(index + 1))).collect();
                models.push(model(a, level(0)));
                models
            }
            (None, Some(a)) => vec![Self { key: ModelKey::Skeletal { path: a.mesh.clone(), skins: a.skins.clone() }, actor, draw: SpawnedDraw::Skeletal(a), lod: None }],
            (None, None) => Vec::new(),
        }
    }
}

pub(super) struct ModelBuild {
    task: Task<std::thread::Result<(Game, PendingAssets, BuiltModel)>>,
}

struct BuiltModel {
    animations: AnimationPackages,
    model: Option<SpawnModel>,
    switches: Vec<((PackageId, usize), SwitchImage)>,
}

impl BuiltModel {
    fn new(built: &mut Game, materials: &MaterialCache, animations: AnimationPackages, model: Option<SpawnModel>) -> Self {
        let switches = if model.is_some() { switched_images(built, materials) } else { Vec::new() };
        Self { animations, model, switches }
    }
}

impl ModelBuild {
    pub(super) fn start(game: &Game, assets: &AssetStores, vm_animations: &VmAnimations, animations: &Arc<AnimationPackages>, key: &ModelKey) -> Self {
        let materials = MaterialCache::default();
        let task = match key.clone() {
            ModelKey::Static { path, skins } => build_in_background(game, assets, move |built, pending| {
                let model = build_static_model(built, pending, &materials, &path, &skins);
                BuiltModel::new(built, &materials, HashMap::new(), model)
            }),
            ModelKey::Skeletal { path, skins } => {
                let (vm_animations, shared) = (vm_animations.clone(), Arc::clone(animations));
                build_in_background(game, assets, move |built, pending| {
                    let mut animations = AnimationReads { shared, new: HashMap::new() };
                    let model = build_skeletal_model(built, pending, &materials, &vm_animations, &mut animations, &path, &skins);
                    BuiltModel::new(built, &materials, animations.new, model)
                })
            }
        };
        Self { task }
    }
}

impl MeshActor {
    fn saved_light(&self, loader: &Loader, map: &str) -> Option<Arc<p2_assets::StaticMeshInstance>> {
        let (package, index) = loader.loaded_export_by_path_of_class(self.instance.as_deref()?, STATIC_INSTANCE_CLASS)?;
        // Light numbers in an instance belong to the map that saved it.
        if package != loader.loaded_id(map_name(map))? {
            return None;
        }
        let loaded = loader.package(package);
        let export = loaded.package.exports.get(index)?;
        p2_assets::read_static_mesh_instance(&loaded.package, &loaded.data, export).ok().map(Arc::new)
    }

    fn unshadowed(&self) -> bool {
        !self.movable && !self.shadow_cast
    }

    fn follow(&self) -> FollowActor {
        FollowActor { actor: self.object, scale: self.scale, pre_pivot: self.pre_pivot, skeletal: None }
    }
}

pub(super) fn lit_static_sections(meshes: &mut Assets<Mesh>, sections: &[SectionView]) -> Vec<SectionView> {
    let copies = relit_sections(meshes, sections);
    for section in &copies {
        if let Some(mut mesh) = meshes.get_mut(&section.mesh)
            && !mesh.contains_attribute(Mesh::ATTRIBUTE_COLOR)
        {
            let count = mesh.count_vertices();
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; count]);
        }
    }
    copies
}

pub(super) fn static_actor_sections(meshes: &mut Assets<Mesh>, mesh: &Arc<StaticMesh>, sections: &[SectionView], follow: FollowActor, unlit: bool) -> (Vec<SectionView>, Option<ActorLit>) {
    let mirrored = crate::actors::mirrored_scale(follow.scale);
    if unlit && !mirrored {
        return (sections.to_vec(), None);
    }
    let copies = if unlit { relit_sections(meshes, sections) } else { lit_static_sections(meshes, sections) };
    if mirrored {
        for section in &copies {
            if let Some(mut copy) = meshes.get_mut(&section.mesh) {
                copy.invert_winding().ok();
            }
        }
    }
    let lit = (!unlit).then(|| ActorLit::static_mesh(follow.actor, Arc::clone(mesh), follow.scale, follow.pre_pivot));
    (copies, lit)
}

fn spawn_actor_model(spawned: SpawnedActor, origin: Vec3, map: Option<&str>, t: &mut SpawnTargets) {
    let Some(Some(model)) = t.spawned.spawn_models.get(&spawned.key) else { return };
    let SpawnedActor { actor, draw, lod, .. } = spawned;
    let unshadowed = matches!(&draw, SpawnedDraw::Static(mesh) if mesh.unshadowed());
    let (mut sections, follow, lit, only_from) = match (model, draw) {
        (SpawnModel::Static { mesh, sections }, SpawnedDraw::Static(a)) => {
            let (mut sections, lit) = static_actor_sections(&mut t.assets.meshes, mesh, sections, a.follow(), a.lighting.unlit);
            for section in sections.iter_mut().filter(|_| lit.is_some()) {
                section.no_scene_lights = true;
            }
            let lit = lit.map(|lit| {
                let instance = map.zip(t.play.world()).and_then(|(map, world)| a.saved_light(world.loader(), map));
                lit.with_mesh_lighting(a.pick, instance)
            });
            (sections, a.follow(), lit, a.only_from)
        }
        (SpawnModel::Skeletal { mesh, sections, animated }, SpawnedDraw::Skeletal(a)) => {
            let mut item = animated.clone();
            item.actor = Some(actor);
            t.animated.0.push(item);
            let lit = ActorLit::mesh_points(actor, &mesh.positions, (mesh.scale, mesh.origin, mesh.rot_origin), a.scale, &a.lighting);
            (sections.clone(), FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: Some((mesh.scale, mesh.origin, mesh.rot_origin)) }, lit, None)
        }
        (SpawnModel::Vertex(model), SpawnedDraw::Skeletal(a)) => {
            let (sections, handles) = model.instance(|mesh| t.assets.meshes.add(mesh));
            t.vertex_meshes.0.push(VertexMeshItem::new(actor, Arc::clone(model), handles));
            let lit = ActorLit::mesh_points(actor, &model.mesh.positions, model.mesh_frame(), a.scale, &a.lighting);
            (sections, FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: Some(model.mesh_frame()) }, lit, None)
        }
        _ => return,
    };
    for section in &mut sections {
        section.bind_skin_color(actor, None);
    }
    let (placed, shown) = match shown_place(t.play, actor) {
        Some((hidden, (location, rotation))) => (follow.transform(location, rotation), if hidden { Visibility::Hidden } else { Visibility::Inherited }),
        None => (Transform::default(), Visibility::Inherited),
    };
    let parent = spawn_actor_root(t.commands, actor, origin);
    p2_render::world::view::restrict_actor_view(t.commands, parent, only_from);
    let look = (&mut t.assets.actor_materials, ActorLook::Spawned);
    let shown = if lod.as_ref().is_some_and(|lod| !lod.drawn_at(None)) { Visibility::Hidden } else { shown };
    match (lod, unshadowed) {
        (Some(lod), true) => spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, (lod, shown, NoSunCast)),
        (Some(lod), false) => spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, (lod, shown)),
        (None, true) => spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, (shown, NoSunCast)),
        (None, false) => spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, shown),
    }
}

fn latest_actor_looks(spawned: &mut [crate::play::Spawned]) -> FxHashSet<ObjectId> {
    let mut restyled = FxHashSet::default();
    // Several VM ticks can reach one frame. A later look replaces the model, but never the emitter spawn.
    for event in spawned.iter_mut().rev() {
        if restyled.contains(&event.actor) {
            event.restyled = false;
            event.mesh = None;
            event.skeletal = None;
            event.sprite = None;
            event.corona = None;
        } else if event.restyled {
            restyled.insert(event.actor);
        }
    }
    restyled
}

impl SpawnTargets<'_, '_, '_> {
    fn remove_models(&mut self, actors: FxHashSet<ObjectId>) {
        if actors.is_empty() {
            return;
        }
        let roots: bevy::ecs::entity::EntityHashSet = self.actor_models.iter().filter(|(_, model, _)| actors.contains(&model.0)).map(|(entity, _, _)| entity).collect();
        for &entity in &roots {
            self.commands.entity(entity).despawn();
        }
        for (entity, follows, parent) in self.followers {
            let under_root = parent.is_some_and(|p| roots.contains(&p.parent()));
            if !under_root && followed_actor(follows).is_some_and(|actor| actors.contains(&actor)) {
                self.commands.entity(entity).despawn();
            }
        }
        self.animated.0.retain(|item| item.actor.is_none_or(|actor| !actors.contains(&actor)));
        self.vertex_meshes.0.retain(|item| !actors.contains(&item.actor));
        self.commands.queue(move |world: &mut bevy::ecs::world::World| p2_render::world::placements::retire_fixed(world, actors));
    }
}

impl Session {
    pub(super) fn update_spawned(&mut self, t: &mut SpawnTargets) {
        let Some(world) = t.play.world_mut() else { return };
        let budget = if world.presented() { MODEL_TAKE_IN_BUDGET } else { std::time::Duration::from_millis(16) };
        let mut spawned = world.take_spawned();
        let mut restyled = t.spawned.prepare_looks(world, &mut spawned, &mut t.assets.actor_materials);
        let origin = world.origin();
        if !restyled.is_empty() {
            t.spawned.retire_models(&restyled);
            t.particles.waiting_sprites.retain(|sprite| !restyled.contains(&sprite.object));
            t.particles.waiting_coronas.retain(|corona| !restyled.contains(&corona.object));
            restyled.retain(|actor| !t.spawned.replacement_colors.contains_key(actor));
            t.remove_models(restyled);
        }
        if !spawned.is_empty() {
            let emitters = spawned.iter_mut().filter_map(|s| s.emitter.take().map(|emitter| (s.actor, emitter))).collect();
            let started = std::time::Instant::now();
            particles::add_particles(emitters, origin, t);
            t.times.add("spawned: emitters added", started);
        }
        self.refresh_particle_looks(t);
        if spawned.is_empty() && t.spawned.pending() == 0 && t.particles.waiting_sprites.is_empty() && t.particles.waiting_coronas.is_empty() {
            return;
        }
        let started = std::time::Instant::now();
        t.particles.waiting_sprites.extend(spawned.iter_mut().filter_map(|s| s.sprite.take()));
        t.particles.waiting_coronas.extend(spawned.iter_mut().filter_map(|s| s.corona.take()));
        let found: Vec<SpawnedActor> = spawned.into_iter().flat_map(|s| SpawnedActor::new(s.actor, s.mesh, s.skeletal)).collect();
        let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) else {
            t.spawned.spawn_waiting.extend(found);
            return;
        };
        let taking = std::time::Instant::now();
        let texture_budget = if t.spawned.spawn_builds.is_empty() { budget } else { budget / 2 };
        let mut ready = t.spawned.texture_builds.extract_if(.., |_, build| build.task.is_finished());
        while taking.elapsed() < texture_budget && let Some((path, TextureBuild { image, task })) = ready.next() {
            let texture = match take_in(task, game, t.assets) {
                Some((_, texture)) => texture,
                None => {
                    bevy::log::warn!("actor texture {path}: its read failed");
                    None
                }
            };
            if !t.assets.images.contains(&image) {
                let clear = Image::new_fill(Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, TextureDimension::D2, &[0; 4], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
                t.assets.images.insert(&image, clear).ok();
            }
            t.spawned.actor_textures.insert(path, texture);
        }
        drop(ready);
        let (particles, textures) = (&mut *t.particles, &mut *t.spawned);
        for texture in particles.waiting_sprites.iter().map(|sprite| &sprite.texture).chain(particles.waiting_coronas.iter().map(|corona| &corona.texture)) {
            actor_image(&textures.actor_textures, &mut textures.texture_builds, game, t.assets, texture);
        }
        let sprites: Vec<_> = particles.waiting_sprites.extract_if(.., |sprite| textures.actor_textures.contains_key(&sprite.texture)).collect();
        let coronas: Vec<_> = particles.waiting_coronas.extract_if(.., |corona| textures.actor_textures.contains_key(&corona.texture)).collect();
        t.times.add("spawned: textures", started);
        let started = std::time::Instant::now();
        let mut ready = t.spawned.spawn_builds.extract_if(.., |_, build| build.task.is_finished());
        // Always admit the first ready model, even if a single large texture overran.
        let mut first = true;
        while (first || taking.elapsed() < budget) && let Some((key, ModelBuild { task })) = ready.next() {
            first = false;
            let model = match take_in(task, game, t.assets) {
                Some((built, BuiltModel { animations, model, switches })) => {
                    t.switches.adopt(game, &built, switches);
                    for (id, animations) in animations {
                        if let Some(id) = game.same_package(&built, id) {
                            Arc::make_mut(&mut self.animations).entry(id).or_insert(animations);
                        }
                    }
                    model
                }
                None => {
                    bevy::log::warn!("spawned model {key:?}: its build failed");
                    None
                }
            };
            keep_static_meshes(&mut t.assets.meshes, model.as_ref());
            t.particles.attach_late_meshes(model.as_ref(), &key, &t.assets.meshes);
            t.spawned.spawn_models.insert(key, model);
        }
        drop(ready);
        t.times.add("spawned: built models taken in", started);
        let started = std::time::Instant::now();
        let mut waiting = std::mem::take(&mut t.spawned.spawn_waiting);
        waiting.extend(found);
        let ready = t.spawned.ready_replacements(&waiting, &mut t.assets.actor_materials);
        t.remove_models(ready);
        for spawned in waiting {
            if t.play.world().is_some_and(|world| world.is_gone(spawned.actor)) {
                continue;
            }
            match t.spawned.spawn_models.get(&spawned.key) {
                Some(_) if t.spawned.replacement_colors.contains_key(&spawned.actor) => {
                    t.spawned.spawn_waiting.push(spawned);
                    continue;
                }
                Some(Some(_)) => {
                    spawn_actor_model(spawned, origin, self.map.as_deref(), t);
                    continue;
                }
                Some(None) => continue,
                None => {}
            }
            if !t.spawned.spawn_builds.contains_key(&spawned.key) {
                let build = ModelBuild::start(game, t.assets, &self.vm_animations, &self.animations, &spawned.key);
                t.spawned.spawn_builds.insert(spawned.key.clone(), build);
            }
            t.spawned.spawn_waiting.push(spawned);
        }
        t.times.add("spawned: actors given models, builds started", started);
        self.add_sprites(sprites, origin, t);
        self.add_coronas(coronas, origin, t);
    }
}

#[derive(bevy::ecs::prelude::Component)]
pub(super) struct ProjectorTagged;

pub(super) struct SpawnTargets<'a, 'w, 's> {
    pub(super) assets: &'a mut AssetStores<'w>,
    pub(super) spawned: &'a mut SpawnedActors,
    pub(super) particles: &'a mut Particles,
    pub(super) animated: &'a mut Animated,
    pub(super) vertex_meshes: &'a mut VertexMeshes,
    pub(super) play: &'a mut Play,
    pub(super) switches: &'a mut MaterialSwitches,
    pub(super) actor_models: &'a Query<'w, 's, (Entity, &'static ActorModel, Has<MapModel>)>,
    pub(super) followers: &'a Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static ChildOf>), Without<CanvasDrawn>>,
    pub(super) commands: &'a mut Commands<'w, 's>,
    pub(super) times: &'a mut FrameTimes,
}

#[derive(SystemParam)]
pub(super) struct SpawnParams<'w, 's> {
    settings: Option<Res<'w, p2_host::settings::Settings>>,
    assets: AssetStores<'w>,
    spawned: ResMut<'w, SpawnedActors>,
    particles: ResMut<'w, Particles>,
    animated: ResMut<'w, Animated>,
    vertex_meshes: ResMut<'w, VertexMeshes>,
    play: ResMut<'w, Play>,
    switches: ResMut<'w, MaterialSwitches>,
    actor_models: Query<'w, 's, (Entity, &'static ActorModel, Has<MapModel>)>,
    followers: Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static ChildOf>), Without<CanvasDrawn>>,
    commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
}

pub(super) fn present_spawned(mut session: ResMut<Session>, mut t: SpawnParams) {
    let started = std::time::Instant::now();
    t.particles.follow_gpu_particles(t.settings.as_deref());
    session.update_spawned(&mut SpawnTargets {
        assets: &mut t.assets,
        spawned: &mut t.spawned,
        particles: &mut t.particles,
        animated: &mut t.animated,
        vertex_meshes: &mut t.vertex_meshes,
        play: &mut t.play,
        switches: &mut t.switches,
        actor_models: &t.actor_models,
        followers: &t.followers,
        commands: &mut t.commands,
        times: &mut t.times,
    });
    t.times.add("spawned", started);
}

#[derive(SystemParam)]
pub(super) struct ProjectionParams<'w, 's> {
    projectors: ResMut<'w, Projectors>,
    play: ResMut<'w, Play>,
    followers: Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static MeshTag>), Without<CanvasDrawn>>,
    untagged: Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static MeshTag>), (Without<CanvasDrawn>, Without<ProjectorTagged>)>,
    images: ResMut<'w, Assets<Image>>,
    animated: ResMut<'w, AnimatedImages>,
    collision: Option<Res<'w, LevelCollision>>,
    particle_projectors: Option<ResMut<'w, p2_render::effects::particle_draw::sprites::ParticleProjectors>>,
    commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
    ages: Query<'w, 's, &'static mut p2_render::effects::wounds::DecalAge>,
    pieces: Query<'w, 's, &'static bevy::ecs::hierarchy::Children>,
}

pub(super) fn present_projections(mut session: ResMut<Session>, mut t: ProjectionParams) {
    let started = std::time::Instant::now();
    update_projections(&mut session, &mut t);
    t.times.add("projections", started);
}

impl Projectors {
    fn drop_decal(&mut self, actor: ObjectId, commands: &mut Commands, world: &mut PlayWorld) {
        self.mover_decals.remove(&actor);
        if let Some(entity) = self.dynamic_decals.remove(&actor) {
            commands.entity(entity).despawn();
        }
        world.unwatch(actor);
    }

    fn abandon(&mut self, actor: ObjectId, lifetime: f32, world: &mut PlayWorld) -> Option<Entity> {
        let entity = self.dynamic_decals.remove(&actor)?;
        self.mover_decals.remove(&actor);
        world.unwatch(actor);
        let end = if lifetime == 0.0 { f32::INFINITY } else { world.level_time() + lifetime };
        self.abandoned.push((entity, end));
        Some(entity)
    }

    fn expire_abandoned(&mut self, now: f32, commands: &mut Commands) {
        self.abandoned.retain(|&(entity, end)| now < end || {
            commands.entity(entity).despawn();
            false
        });
    }
}

/// Ours, not retail's: with decal aging on, an abandoned projection fades out over its last second.
fn end_abandoned_age(ages: &mut Query<&mut p2_render::effects::wounds::DecalAge>, pieces: &Query<&bevy::ecs::hierarchy::Children>, decal: Entity, lifetime: f32) {
    let children = pieces.get(decal).map(|children| children.to_vec()).unwrap_or_default();
    for piece in std::iter::once(decal).chain(children) {
        if let Ok(mut age) = ages.get_mut(piece) {
            age.end_in(lifetime);
        }
    }
}

fn projector_decal(found: &ProjectorImage, gradient: Option<Handle<Image>>, tag: u32) -> ClusteredDecal {
    ClusteredDecal {
        base_color_texture: Some(found.image.clone()),
        metallic_roughness_texture: found.uv.clone(),
        emissive_texture: gradient,
        tag,
        ..Default::default()
    }
}

fn update_projections(session: &mut Session, t: &mut ProjectionParams) {
    let Some(world) = t.play.world_mut() else { return };
    let projectors = &mut *t.projectors;
    let gone: Vec<ObjectId> = projectors.dynamic_decals.keys().copied().filter(|&actor| world.is_gone(actor)).collect();
    for actor in gone {
        projectors.drop_decal(actor, &mut t.commands, world);
    }
    let mover_gone: Vec<ObjectId> = projectors.mover_decals.iter().filter(|(_, decal)| world.is_gone(decal.mover)).map(|(&projector, _)| projector).collect();
    for projector in mover_gone {
        projectors.drop_decal(projector, &mut t.commands, world);
    }
    projectors.expire_abandoned(world.level_time(), &mut t.commands);
    if let Some(particles) = t.particle_projectors.as_deref_mut() {
        particles.list.retain(|held| projectors.dynamic_decals.values().chain(projectors.abandoned.iter().map(|(entity, _)| entity)).any(|&decal| decal == held.decal));
    }
    let origin = world.origin();
    for (projector, decal) in &projectors.mover_decals {
        if (world.changed(decal.mover) || world.shown.places.glides(decal.mover))
            && let Some(&entity) = projectors.dynamic_decals.get(projector)
            && let Some((location, rotation)) = world.place(decal.mover)
        {
            t.commands.entity(entity).try_insert(decal.place(mover_pose(origin, location, rotation)));
        }
    }
    let mut changed: FxHashSet<ObjectId> = FxHashSet::default();
    if let Some(actors) = world.take_projector_actors() {
        changed.extend(actors.symmetric_difference(&projectors.projector_actors));
        projectors.projector_actors = actors;
    }
    let movers: FxHashSet<ObjectId> = projectors.mover_decals.values().map(|decal| decal.mover).collect();
    changed.extend(movers.symmetric_difference(&projectors.decal_movers));
    projectors.decal_movers = movers;
    if !changed.is_empty() {
        for (entity, follow, tag) in &t.followers {
            if followed_actor(follow).is_some_and(|actor| changed.contains(&actor)) {
                let glow = tag.map_or(0, |tag| tag.value & (u32::MAX << GLOW_TAG_SHIFT));
                t.commands.entity(entity).try_insert(MeshTag::new(projector_mesh_tag(follow, &projectors.projector_actors, &projectors.decal_movers) | glow));
            }
        }
    }
    for (entity, follow, tag) in &t.untagged {
        let held = tag.map_or(0, |tag| tag.value & (u32::MAX << GLOW_TAG_SHIFT));
        t.commands.entity(entity).try_insert((MeshTag::new(projector_mesh_tag(follow, &projectors.projector_actors, &projectors.decal_movers) | held), ProjectorTagged));
    }
    let events = world.take_projections();
    if events.is_empty() {
        return;
    }
    let Some(game) = open_game(&mut session.library, session.map_system.as_deref()) else { return };
    for (event, projector) in events {
        match event {
            ProjectorEvent::Attach(actor) => {
                let Some(projector) = projector else { continue };
                let Some(found) = cached_projector_image(&mut projectors.decal_images, Some(&mut *game), |picture| t.animated.add_picture(&mut t.images, picture), &projector.texture) else { continue };
                let spans = projector_spans(&projector, found.size, t.collision.as_deref().and_then(LevelCollision::model));
                let frustum_box = projector_box(projector.location, projector.rotation, spans.side, spans.frustum);
                let transform = Transform::from_translation(origin) * frustum_box;
                let mover = projector.follows.and_then(|mover| {
                    let world = t.play.world().filter(|world| !world.is_gone(mover))?;
                    let (location, rotation) = world.tick_place(mover)?;
                    Some(MoverDecal::new(mover, mover_pose(origin, location, rotation), transform))
                });
                let tag = projector_tag(&projector, found.final_blend) | if mover.is_some() { decal_tag::ON_MOVER } else { 0 };
                bevy::log::debug!(
                    "projector {actor:?} attached: {}, targets {:#x}, blending {:?}/{:?}, tag {tag:x}",
                    projector.texture,
                    projector.targets.0,
                    projector.blending,
                    projector.material_blending
                );
                let column = projector.gradient.as_deref().and_then(|path| gradient_column(game, path));
                let mut gradient = |span| column.as_deref().map(|column| t.images.add(gradient_image(column, projector.max_trace, span)));
                let decal = projector_decal(&found, gradient(spans.frustum), tag);
                let entity = t.commands.spawn((MapScoped, decal, transform, p2_render::effects::wounds::DecalAge::new(tag, projector.life, &projector.texture))).id();
                let frustum_from_box = frustum_box.to_matrix().inverse();
                for span in spans.bsp_only {
                    let piece = Transform::from_matrix(frustum_from_box * projector_box(projector.location, projector.rotation, spans.side, span).to_matrix());
                    let decal = projector_decal(&found, gradient(span), bsp_only(tag));
                    t.commands.spawn((decal, piece, p2_render::effects::wounds::DecalAge::new(bsp_only(tag), projector.life, &projector.texture), ChildOf(entity)));
                }
                if let (Some(project_tag), Some(particles)) = (projector.particles, t.particle_projectors.as_deref_mut())
                    && let Some(layer) = particles.layer(&mut t.images, &projector.texture, || texture_rgba(&mut *game, &projector.texture))
                {
                    let shape = projector_shape(&projector, found.size);
                    let record = p2_render::effects::particle_draw::sprites::projector_record(p2_unreal::projector::texture_rows(&shape), origin, projector.blending as u32, shape.fov != 0, layer);
                    let bounds = p2_unreal::projector::frustum(&shape).bounds();
                    particles.list.push(p2_render::effects::particle_draw::sprites::ParticleProjector { tag: project_tag, bounds, decal: entity, record });
                }
                if let Some(old) = projectors.dynamic_decals.insert(actor, entity) {
                    t.commands.entity(old).despawn();
                }
                match mover {
                    Some(mover) => projectors.mover_decals.insert(actor, mover),
                    None => projectors.mover_decals.remove(&actor),
                };
                if let Some(world) = t.play.world_mut() {
                    world.watch(actor);
                }
            }
            ProjectorEvent::Detach(actor) => {
                if let Some(world) = t.play.world_mut() {
                    projectors.drop_decal(actor, &mut t.commands, world);
                }
            }
            ProjectorEvent::Abandon(actor, lifetime) => {
                if let Some(world) = t.play.world_mut()
                    && let Some(entity) = projectors.abandon(actor, lifetime, world)
                {
                    end_abandoned_age(&mut t.ages, &t.pieces, entity, lifetime);
                }
            }
        }
    }
}

impl Session {
    pub(super) fn queue_canvas_model(&mut self, key: ModelKey, t: &mut HudParams) -> std::task::Poll<Option<CanvasActor>> {
        let builds = &mut t.spawned.spawn_builds;
        if let Some(at) = builds.get_index_of(&key) {
            builds.swap_indices(0, at);
        } else if let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) {
            let build = ModelBuild::start(game, &t.assets, &self.vm_animations, &self.animations, &key);
            builds.shift_insert(0, key, build);
        } else {
            return std::task::Poll::Ready(None);
        }
        std::task::Poll::Pending
    }

    /// `None` until the texture has been read, and for good when it cannot be.
    pub(super) fn canvas_texture(&mut self, path: &str, spawned: &mut SpawnedActors, assets: &AssetStores) -> Option<ActorTexture> {
        if spawned.actor_textures.contains_key(path) {
            return spawned.texture(path);
        }
        if !spawned.texture_builds.contains_key(path) {
            let game = open_game(&mut self.library, self.map_system.as_deref())?;
            spawned.texture_builds.insert(path.to_owned(), TextureBuild::start(game, assets, path));
        }
        None
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/spawned.rs"]
mod tests;
