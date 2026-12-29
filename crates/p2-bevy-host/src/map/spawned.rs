use super::*;
use super::scene::{AnimationPackages, AnimationReads, VmAnimations};
use indexmap::IndexMap;
use rustc_hash::FxBuildHasher;
use p2_render::effects::animated_images::AnimatedImages;
use p2_render::effects::decal_tag;
use p2_render::world::components::StaticMeshLod;
use bevy::asset::RenderAssetUsages;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::math::Affine3A;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::panic::{AssertUnwindSafe, catch_unwind};

type Builds<K, T> = IndexMap<K, T, FxBuildHasher>;

const STATIC_MESH_CLASS: &str = "StaticMesh";
const MODEL_TAKE_IN_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

#[expect(clippy::large_enum_variant, reason = "one per mesh in the spawn cache, never moved in bulk")]
pub(super) enum SpawnModel {
    Static { mesh: Arc<StaticMesh>, sections: Vec<SectionView> },
    Skeletal { mesh: Arc<SkeletalMesh>, sections: Vec<SectionView>, animated: Option<AnimatedMesh> },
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

#[derive(Resource, Default)]
pub struct SpawnedActors {
    pub(super) spawn_models: HashMap<ModelKey, Option<SpawnModel>>,
    pub(super) spawn_builds: Builds<ModelKey, ModelBuild>,
    pub(super) texture_builds: Builds<String, TextureBuild>,
    spawn_waiting: Vec<SpawnedActor>,
    pub(super) actor_textures: FxHashMap<String, Option<ActorTexture>>,
}

impl SpawnedActors {
    fn retire_models(&mut self, restyled: &FxHashSet<ObjectId>, shown: &mut [CanvasActor]) {
        self.spawn_waiting.retain(|waiting| !restyled.contains(&waiting.actor));
        for call in shown {
            call.restyled |= restyled.contains(&call.actor);
        }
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
        let skin = skins.get(i).and_then(Option::as_ref);
        skin.and_then(|skin| cache.skin_images(game, t, skin)).or_else(|| cache.images(game, t, mesh_id, materials.get(i).copied().unwrap_or(0)))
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
    let animated = vm_animations.animate(animations, game, mesh_id, handles, &mesh, &[IDLE_ANIMATION]).map(|(item, _)| item);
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
}

impl ModelBuild {
    pub(super) fn start(game: &Game, assets: &AssetStores, vm_animations: &VmAnimations, animations: &Arc<AnimationPackages>, key: &ModelKey) -> Self {
        let materials = MaterialCache::default();
        let task = match key.clone() {
            ModelKey::Static { path, skins } => build_in_background(game, assets, move |built, pending| BuiltModel {
                animations: HashMap::new(),
                model: build_static_model(built, pending, &materials, &path, &skins),
            }),
            ModelKey::Skeletal { path, skins } => {
                let (vm_animations, shared) = (vm_animations.clone(), Arc::clone(animations));
                build_in_background(game, assets, move |built, pending| {
                    let mut animations = AnimationReads { shared, new: HashMap::new() };
                    let model = build_skeletal_model(built, pending, &materials, &vm_animations, &mut animations, &path, &skins);
                    BuiltModel { animations: animations.new, model }
                })
            }
        };
        Self { task }
    }
}

fn static_actor_sections(meshes: &mut Assets<Mesh>, mesh: &Arc<StaticMesh>, sections: &[SectionView], a: &MeshActor) -> (Vec<SectionView>, Option<ActorLit>) {
    let mirrored = crate::actors::mirrored_scale(a.scale);
    if a.lighting.unlit && !mirrored {
        return (sections.to_vec(), None);
    }
    let copies = relit_sections(meshes, sections);
    if mirrored {
        for section in &copies {
            if let Some(mut copy) = meshes.get_mut(&section.mesh) {
                copy.invert_winding().ok();
            }
        }
    }
    let lit = (!a.lighting.unlit).then(|| ActorLit::static_mesh(a.object, Arc::clone(mesh), a.scale, a.pre_pivot));
    (copies, lit)
}

fn spawn_actor_model(spawned: SpawnedActor, origin: Vec3, t: &mut SpawnTargets) {
    let Some(Some(model)) = t.spawned.spawn_models.get(&spawned.key) else { return };
    let SpawnedActor { actor, draw, lod, .. } = spawned;
    let (sections, follow, lit) = match (model, draw) {
        (SpawnModel::Static { mesh, sections }, SpawnedDraw::Static(a)) => {
            let (mut sections, lit) = static_actor_sections(&mut t.assets.meshes, mesh, sections, &a);
            for section in sections.iter_mut().filter(|_| lit.is_some()) {
                section.no_scene_lights = true;
            }
            (sections, FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: None }, lit)
        }
        (SpawnModel::Skeletal { mesh, sections, animated }, SpawnedDraw::Skeletal(a)) => {
            if let Some(item) = animated {
                let mut item = item.clone();
                item.actor = Some(actor);
                t.animated.0.push(item);
            }
            let lit = ActorLit::mesh_points(actor, &mesh.positions, (mesh.scale, mesh.origin, mesh.rot_origin), a.scale, &a.lighting);
            (sections.clone(), FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: Some((mesh.scale, mesh.origin, mesh.rot_origin)) }, lit)
        }
        (SpawnModel::Vertex(model), SpawnedDraw::Skeletal(a)) => {
            let (sections, handles) = model.instance(|mesh| t.assets.meshes.add(mesh));
            t.vertex_meshes.0.push(VertexMeshItem::new(actor, Arc::clone(model), handles));
            let lit = ActorLit::mesh_points(actor, &model.mesh.positions, model.mesh_frame(), a.scale, &a.lighting);
            (sections, FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: Some(model.mesh_frame()) }, lit)
        }
        _ => return,
    };
    let (placed, shown) = match shown_place(t.play, actor) {
        Some((hidden, (location, rotation))) => (follow.transform(location, rotation), if hidden { Visibility::Hidden } else { Visibility::Inherited }),
        None => (Transform::default(), Visibility::Inherited),
    };
    let parent = spawn_actor_root(t.commands, actor, origin);
    let look = (&mut t.assets.actor_materials, ActorLook::Spawned);
    match lod {
        Some(lod) => {
            let shown = if lod.drawn_at(None) { shown } else { Visibility::Hidden };
            spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, (lod, shown));
        }
        None => spawn_actor_sections(t.commands, parent, sections, placed, (actor, follow), look, lit, shown),
    }
}

fn latest_actor_looks(spawned: &mut [crate::play::Spawned]) -> FxHashSet<ObjectId> {
    let mut restyled = FxHashSet::default();
    // Several VM ticks can reach one frame. A later look replaces the model, but never the emitter spawn.
    for event in spawned.iter_mut().rev() {
        if restyled.contains(&event.actor) {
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

impl Session {
    pub(super) fn update_spawned(&mut self, t: &mut SpawnTargets) {
        self.retexture_particles(t);
        let Some(world) = t.play.world_mut() else { return };
        let budget = if world.presented() { MODEL_TAKE_IN_BUDGET } else { std::time::Duration::from_millis(16) };
        let mut spawned = world.take_spawned();
        let restyled = latest_actor_looks(&mut spawned);
        if !restyled.is_empty() {
            let roots: bevy::ecs::entity::EntityHashSet = t.actor_models.iter().filter(|(_, model, _)| restyled.contains(&model.0)).map(|(entity, _, _)| entity).collect();
            for &entity in &roots {
                t.commands.entity(entity).despawn();
            }
            for (entity, follows, parent) in t.followers {
                let under_root = parent.is_some_and(|p| roots.contains(&p.parent()));
                if !under_root && followed_actor(follows).is_some_and(|actor| restyled.contains(&actor)) {
                    t.commands.entity(entity).despawn();
                }
            }
            t.spawned.retire_models(&restyled, &mut t.hud.canvas_actors);
            t.animated.0.retain(|item| item.actor.is_none_or(|actor| !restyled.contains(&actor)));
            t.vertex_meshes.0.retain(|item| !restyled.contains(&item.actor));
            t.particles.waiting_sprites.retain(|sprite| !restyled.contains(&sprite.object));
            t.particles.waiting_coronas.retain(|corona| !restyled.contains(&corona.object));
        }
        if spawned.is_empty() && t.spawned.pending() == 0 && t.particles.waiting_sprites.is_empty() && t.particles.waiting_coronas.is_empty() {
            return;
        }
        let origin = world.origin();
        let emitters = spawned.iter_mut().filter_map(|s| s.emitter.take().map(|emitter| (s.actor, emitter))).collect();
        let started = std::time::Instant::now();
        self.add_particles(emitters, origin, t);
        t.times.add("spawned: emitters added", started);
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
                Some((built, BuiltModel { animations, model })) => {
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
        for spawned in waiting {
            if t.play.world().is_some_and(|world| world.is_gone(spawned.actor)) {
                continue;
            }
            match t.spawned.spawn_models.get(&spawned.key) {
                Some(Some(_)) => {
                    spawn_actor_model(spawned, origin, t);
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
    pub(super) hud: &'a mut Hud,
    pub(super) animated: &'a mut Animated,
    pub(super) vertex_meshes: &'a mut VertexMeshes,
    pub(super) play: &'a mut Play,
    pub(super) actor_models: &'a Query<'w, 's, (Entity, &'static ActorModel, Has<MapModel>)>,
    pub(super) followers: &'a Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static ChildOf>), Without<CanvasDrawn>>,
    pub(super) commands: &'a mut Commands<'w, 's>,
    pub(super) times: &'a mut FrameTimes,
}

#[derive(SystemParam)]
pub(super) struct SpawnParams<'w, 's> {
    assets: AssetStores<'w>,
    spawned: ResMut<'w, SpawnedActors>,
    particles: ResMut<'w, Particles>,
    hud: ResMut<'w, Hud>,
    animated: ResMut<'w, Animated>,
    vertex_meshes: ResMut<'w, VertexMeshes>,
    play: ResMut<'w, Play>,
    actor_models: Query<'w, 's, (Entity, &'static ActorModel, Has<MapModel>)>,
    followers: Query<'w, 's, (Entity, AnyOf<(&'static FollowActor, &'static FollowBone)>, Option<&'static ChildOf>), Without<CanvasDrawn>>,
    commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
}

pub(super) fn present_spawned(mut session: ResMut<Session>, mut t: SpawnParams) {
    let started = std::time::Instant::now();
    session.update_spawned(&mut SpawnTargets {
        assets: &mut t.assets,
        spawned: &mut t.spawned,
        particles: &mut t.particles,
        hud: &mut t.hud,
        animated: &mut t.animated,
        vertex_meshes: &mut t.vertex_meshes,
        play: &mut t.play,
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

fn update_projections(session: &mut Session, t: &mut ProjectionParams) {
    let Some(world) = t.play.world_mut() else { return };
    let projectors = &mut *t.projectors;
    let gone: Vec<ObjectId> = projectors.dynamic_decals.keys().copied().filter(|&actor| world.is_gone(actor)).collect();
    for actor in gone {
        projectors.drop_decal(actor, &mut t.commands, world);
    }
    let mover_gone: Vec<ObjectId> = projectors.mover_decals.iter().filter(|(_, decal)| world.actor(decal.mover).is_none_or(|frame| frame.gone)).map(|(&projector, _)| projector).collect();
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
                let Some((image, size, final_blend)) = cached_projector_image(&mut projectors.decal_images, Some(&mut *game), |picture| t.animated.add_picture(&mut t.images, picture), &projector.texture) else { continue };
                let spans = projector_spans(&projector, size, t.collision.as_deref().and_then(LevelCollision::model));
                let frustum_box = projector_box(projector.location, projector.rotation, spans.side, spans.frustum);
                let transform = Transform::from_translation(origin) * frustum_box;
                let mover = projector.follows.and_then(|mover| {
                    let world = t.play.world().filter(|world| !world.is_gone(mover))?;
                    let (location, rotation) = world.tick_place(mover)?;
                    Some(MoverDecal::new(mover, mover_pose(origin, location, rotation), transform))
                });
                let tag = projector_tag(&projector, final_blend) | if mover.is_some() { decal_tag::ON_MOVER } else { 0 };
                bevy::log::debug!(
                    "projector {actor:?} attached: {}, targets {:#x}, blending {:?}/{:?}, tag {tag:x}",
                    projector.texture,
                    projector.targets.0,
                    projector.blending,
                    projector.material_blending
                );
                let column = projector.gradient.as_deref().and_then(|path| gradient_column(game, path));
                let mut gradient = |span| column.as_deref().map(|column| t.images.add(gradient_image(column, projector.max_trace, span)));
                let decal = ClusteredDecal { base_color_texture: Some(image.clone()), emissive_texture: gradient(spans.frustum), tag, ..Default::default() };
                let entity = t.commands.spawn((MapScoped, decal, transform, p2_render::effects::wounds::DecalAge::new(tag, projector.life, &projector.texture))).id();
                let frustum_from_box = frustum_box.to_matrix().inverse();
                for span in spans.bsp_only {
                    let piece = Transform::from_matrix(frustum_from_box * projector_box(projector.location, projector.rotation, spans.side, span).to_matrix());
                    let decal = ClusteredDecal { base_color_texture: Some(image.clone()), emissive_texture: gradient(span), tag: bsp_only(tag), ..Default::default() };
                    t.commands.spawn((decal, piece, p2_render::effects::wounds::DecalAge::new(bsp_only(tag), projector.life, &projector.texture), ChildOf(entity)));
                }
                if let (Some(project_tag), Some(particles)) = (projector.particles, t.particle_projectors.as_deref_mut())
                    && let Some(layer) = particles.layer(&mut t.images, &projector.texture, || texture_rgba(&mut *game, &projector.texture))
                {
                    let shape = projector_shape(&projector, size);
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
    pub(super) fn queue_canvas_model(&mut self, key: ModelKey, t: &mut HudParams) -> std::task::Poll<Option<Entity>> {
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

    pub(super) fn spawn_canvas_static(&mut self, a: &MeshActor, origin: Vec3, call: usize, slot: usize, placed: impl Fn(FollowActor) -> Transform, t: &mut HudParams) -> std::task::Poll<Option<Entity>> {
        let key = static_model_key(&a.static_mesh, &a.skins);
        let Some(model) = t.spawned.spawn_models.get(&key) else {
            return self.queue_canvas_model(key, t);
        };
        let Some(SpawnModel::Static { mesh, sections }) = model else {
            bevy::log::warn_once!("HUD actor {:?}: static mesh {} not built", a.object, a.static_mesh);
            return std::task::Poll::Ready(None);
        };
        let (sections, lit) = static_actor_sections(&mut t.assets.meshes, mesh, sections, a);
        bevy::log::debug!("HUD actor {:?}: {}, skins {:?}, {} sections, overlay slot {slot}", a.object, a.static_mesh, a.skins, sections.len());
        let follow = FollowActor { actor: a.object, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: None };
        let parent = t.commands.spawn((MapScoped, Transform::from_translation(origin), Visibility::default())).id();
        spawn_actor_sections(&mut t.commands, parent, sections, placed(follow), (a.object, follow), (&mut t.assets.actor_materials, ActorLook::Spawned), lit, (OverlaySlot(Some(slot)), CanvasDrawn(call)));
        std::task::Poll::Ready(Some(parent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::{Indices, Mesh3d, PrimitiveTopology};
    use p2_unreal::{Value, classes::Actor};

    const COATING: &str = "Paint.Blue";
    const TEXTURE: &str = "Texture";
    const PANEL: &str = "Props.Panel";

    fn mesh_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId) {
        use p2_test_package::{PackageBuilder, PropertyType};

        let package = "MeshChange";
        let mut p = PackageBuilder::new(package);
        let vector = p.struct_type("Vector");
        for axis in ["X", "Y", "Z"] {
            p.property(vector, axis, PropertyType::Float, 0);
        }
        let actor = p.class("Actor", None);
        p.property(actor, STATIC_MESH_CLASS, PropertyType::Object, 0);
        p.property(actor, "DrawType", PropertyType::Byte, 0);
        p.property(actor, "bUnlit", PropertyType::Bool, 0);
        p.property(actor, "bCollideActors", PropertyType::Bool, 0);
        let lod = p.struct_type("LodSM");
        p.property(lod, "Distance", PropertyType::Float, 0);
        p.property(lod, STATIC_MESH_CLASS, PropertyType::Object, 0);
        p.array_property(actor, "StaticMeshLOD", PropertyType::Struct(lod), 0);
        p.property(actor, "DrawScale", PropertyType::Float, 0);
        p.property(actor, "DrawScale3D", PropertyType::Struct(vector), 0);
        p.array_property(actor, "Skins", PropertyType::Object, 0);
        let dir = p.write_to_temp(tag).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class(package, "Actor").unwrap();
        let actor = vm.new_object(class, None);
        let skin = vm.stub(COATING, TEXTURE);
        assert!(vm.store.set(actor, Actor::DrawType, Value::Byte(p2_assets::EDrawType::StaticMesh as u8)));
        assert!(vm.store.set(actor, Actor::DrawScale, Value::Float(1.0)));
        assert!(vm.store.set(actor, Actor::DrawScale3D, Value::Vector([-1.0, 1.0, 1.0].into())));
        assert!(vm.store.set(actor, Actor::Skins, Value::Array(vec![Value::Object(None), Value::Object(Some(skin))])));
        (vm, actor)
    }

    fn triangle(meshes: &mut Assets<Mesh>) -> (Handle<Mesh>, Arc<StaticMesh>) {
        let mut base = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::all());
        base.insert_indices(Indices::U16(vec![0, 1, 2]));
        let original = meshes.add(base);
        let source = Arc::new(StaticMesh { positions: vec![[0.0; 3]; 3], ..StaticMesh::default() });
        (original, source)
    }

    fn indices(meshes: &Assets<Mesh>, handle: &Handle<Mesh>) -> Vec<usize> {
        meshes.get(handle).unwrap().indices().unwrap().iter().collect()
    }

    #[test]
    fn mesh_flags_lods_and_sparse_skins_follow_only_the_edited_actor() {
        let (mut vm, actor) = mesh_fixture("panel-lods");
        let class = vm.store.object(actor).class.unwrap();
        let peer = vm.new_object(class, None);
        let [near, far] = ["Props.Near", "Props.Far"];
        let [mesh, first, last] = [PANEL, near, far].map(|path| vm.stub(path, STATIC_MESH_CLASS));
        let original = vm.store.get(actor, Actor::Skins).unwrap();
        for field in [Actor::DrawType.erase(), Actor::DrawScale.erase(), Actor::DrawScale3D.erase()] {
            let value = vm.store.get(actor, field).unwrap();
            assert!(vm.store.set(peer, field, value));
        }
        assert!(vm.store.set(peer, Actor::Skins, original.clone()));
        for id in [actor, peer] {
            assert!(vm.store.set(id, Actor::StaticMesh, Value::Object(Some(mesh))));
        }
        let baseline = crate::actors::actor_look(&vm, peer);
        let set = "SetLodStaticMesh";
        for (distance, level) in [(1000.0, first), (500.0, first), (1000.0, last)] {
            let before = crate::actors::actor_look(&vm, actor);
            vm.call_native(set, Some(actor), &mut [Value::Float(distance), Value::Object(Some(level))]).unwrap();
            assert_ne!(before, crate::actors::actor_look(&vm, actor));
        }
        let paint = "Paint.Red";
        let red = vm.stub(paint, TEXTURE);
        let mut meshes = Assets::<Mesh>::default();
        let (handle, source) = triangle(&mut meshes);
        let sections = [SectionView::textured(handle.clone(), None), SectionView::textured(handle.clone(), None)];
        for (values, slots) in [
            (original, vec![None, Some(COATING)]),
            (Value::Array(vec![Value::Object(Some(red))]), vec![Some(paint)]),
            (Value::Array(Vec::new()), vec![]),
        ] {
            assert!(vm.store.set(actor, Actor::Skins, values));
            let skins: Vec<_> = slots.into_iter().map(|slot| slot.map(|path| SkinMaterial::Path(path.to_owned()))).collect();
            let look = crate::actors::actor_look(&vm, actor);
            for enabled in [true, false, true] {
                vm.call_native("SetCollision", Some(actor), &mut [Value::Bool(enabled)]).unwrap();
                assert_eq!(vm.store.get(actor, Actor::bCollideActors), Some(Value::Bool(enabled)));
                assert_eq!(crate::actors::actor_look(&vm, actor), look);
                assert!(!vm.filtered_from_view(actor, None, p2_unreal::ViewScene::Main, &[]));
                let models = SpawnedActor::new(actor, mesh_actor(&vm, actor), None);
                assert_eq!(models.len(), 3);
                for (distance, path) in [(None, PANEL), (Some(499.0), PANEL), (Some(500.0), near), (Some(1000.0), far), (Some(999.0), near), (Some(0.0), PANEL)] {
                    let mut visible = models.iter().filter(|model| model.lod.as_ref().unwrap().drawn_at(distance));
                    let model = visible.next().unwrap();
                    assert!(visible.next().is_none());
                    assert_eq!(model.key, static_model_key(path, &skins));
                    let SpawnedDraw::Static(a) = &model.draw else { panic!() };
                    assert_eq!(a.scale, [-1.0, 1.0, 1.0].into());
                    let (drawn, _) = static_actor_sections(&mut meshes, &source, &sections, a);
                    assert_eq!(drawn.len(), 2);
                    assert!(drawn.iter().all(|section| indices(&meshes, &section.mesh) == [0, 2, 1]));
                }
            }
            assert_eq!(crate::actors::actor_look(&vm, peer), baseline);
            assert_eq!(mesh_actor(&vm, peer).unwrap().skins, [None, Some(SkinMaterial::Path(COATING.to_owned()))]);
            assert_eq!(indices(&meshes, &handle), [0, 1, 2]);
        }
        vm.call_native("ClearLodStaticMesh", Some(actor), &mut []).unwrap();
        let models = SpawnedActor::new(actor, mesh_actor(&vm, actor), None);
        assert_eq!(models.len(), 1);
        assert!(models[0].lod.is_none());
    }

    #[test]
    fn mesh_flags_multiple_draw_type_changes_only_queue_the_final_model() {
        let (mut vm, actor) = mesh_fixture("panel-draw-type");
        let [a, b] = [PANEL, "Props.Replacement"].map(|name| vm.stub(name, STATIC_MESH_CLASS));
        let draw = p2_assets::EDrawType::StaticMesh as u8;
        let mut reports = Vec::new();
        let mut look = crate::actors::actor_look(&vm, actor);
        for (kind, mesh) in [(draw, a), (0, a), (draw, b), (0, b), (draw, a)] {
            assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
            vm.call_native("SetDrawType", Some(actor), &mut [Value::Byte(kind)]).unwrap();
            let next = crate::actors::actor_look(&vm, actor);
            assert_ne!(look, next);
            look = next;
            let mesh = mesh_actor(&vm, actor);
            assert_eq!(mesh.is_some(), kind == draw);
            reports.push(crate::play::Spawned { actor, mesh, skeletal: None, emitter: None, sprite: None, corona: None, restyled: !reports.is_empty() });
        }
        let peer = vm.new_object(vm.store.object(actor).class.unwrap(), None);
        let mut pending = SpawnedActors::default();
        for id in [actor, peer] {
            let mut model = reports[2].mesh.clone().unwrap();
            model.object = id;
            pending.spawn_waiting.extend(SpawnedActor::new(id, Some(model), None));
        }
        let mut world = bevy::ecs::world::World::new();
        let mut overlays = [actor, actor, peer].map(|id| CanvasActor { actor: id, call: 0, entity: world.spawn_empty().id(), slot: None, restyled: false });
        overlays[1].call = 1;
        let restyled = latest_actor_looks(&mut reports);
        pending.retire_models(&restyled, &mut overlays);
        assert_eq!(overlays.map(|overlay| overlay.restyled), [true, true, false]);
        assert_eq!(pending.spawn_waiting.len(), 1);
        assert_eq!(pending.spawn_waiting[0].actor, peer);
        let models: Vec<_> = reports.into_iter().flat_map(|report| SpawnedActor::new(actor, report.mesh, report.skeletal)).collect();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].key, static_model_key(PANEL, &[None, Some(SkinMaterial::Path(COATING.to_owned()))]));
    }

    #[test]
    fn live_mesh_scale_updates_existing_lit_and_unlit_sections_without_touching_shared_indices() {
        use crate::play::StaticSections;
        use p2_render::lighting::actor_light::Shading;
        let (mut vm, actor) = mesh_fixture("live-scale");
        let mesh = vm.stub("Prop", STATIC_MESH_CLASS);
        assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
        let (uniform, axes) = ("SetDrawScale", "SetDrawScale3D");
        let mut world = bevy::ecs::world::World::new();
        let mut meshes = Assets::<Mesh>::default();
        let (original, source) = triangle(&mut meshes);
        let sections = [SectionView::textured(original.clone(), None)];
        world.insert_resource(meshes);
        let mut state = bevy::ecs::system::SystemState::<StaticSections>::new(&mut world);
        for unlit in [true, false] {
            assert!(vm.store.set(actor, Actor::bUnlit, Value::Bool(unlit)));
            assert!(vm.store.set(actor, Actor::DrawScale3D, Value::Vector([1.0; 3].into())));
            let a = mesh_actor(&vm, actor).unwrap();
            let (drawn, lit) = static_actor_sections(&mut world.resource_mut::<Assets<Mesh>>(), &source, &sections, &a);
            assert_eq!(lit.is_none(), unlit);
            let mut section = world.spawn(Mesh3d(drawn[0].mesh.clone()));
            if let Some(lit) = lit {
                section.insert(lit);
            }
            let entity = section.id();
            let mut follow = FollowActor { actor, scale: a.scale, pre_pivot: a.pre_pivot, skeletal: None };
            let mut was_mirrored = false;
            for (setter, arg, mirrored) in [
                (uniform, Value::Float(2.0), false),
                (axes, Value::Vector([-1.0, 1.0, 1.0].into()), true),
                (axes, Value::Vector([-1.0, -1.0, 1.0].into()), false),
                (uniform, Value::Float(-1.0), true),
                (axes, Value::Vector([1.0; 3].into()), true),
                (uniform, Value::Float(1.0), false),
            ] {
                vm.call_native(setter, Some(actor), &mut [arg]).unwrap();
                let old = world.get::<Mesh3d>(entity).unwrap().0.id();
                let previous = follow.scale;
                follow.scale = crate::actors::actor_scale(&vm, actor);
                state.get_mut(&mut world).unwrap().resize(entity, previous, &follow);
                let current = &world.get::<Mesh3d>(entity).unwrap().0;
                assert_eq!(old != current.id(), mirrored != was_mirrored);
                was_mirrored = mirrored;
                let meshes = world.resource::<Assets<Mesh>>();
                assert_eq!(indices(meshes, current), if mirrored { [0, 2, 1] } else { [0, 1, 2] });
                assert_eq!(indices(meshes, &original), [0, 1, 2]);
                if !unlit {
                    let Shading::Vertices { scale, .. } = &world.get::<ActorLit>(entity).unwrap().shading else { panic!() };
                    assert_eq!(*scale, follow.scale);
                }
            }
        }
    }

    #[test]
    fn stationary_mesh_swap_keeps_skin_slots_and_mirrors_only_the_actor_copy() {
        let (mut vm, actor) = mesh_fixture("mesh-change");
        let mut meshes = Assets::<Mesh>::default();
        let (original, source) = triangle(&mut meshes);
        let mut look = crate::actors::actor_look(&vm, actor);
        let setter = "SetStaticMesh";
        let report = |mesh, restyled| crate::play::Spawned { actor, mesh, skeletal: None, emitter: None, sprite: None, corona: None, restyled };
        let mut reports = Vec::new();
        for (path, count) in [("Props.A", 2), ("Props.B", 1)] {
            let mesh = vm.stub(path, STATIC_MESH_CLASS);
            vm.call_native(setter, Some(actor), &mut [Value::Object(Some(mesh))]).unwrap();
            let next = crate::actors::actor_look(&vm, actor);
            assert_ne!(look, next);
            look = next;
            let mut a = mesh_actor(&vm, actor).unwrap();
            reports.push(report(Some(a.clone()), !reports.is_empty()));
            assert_eq!(a.static_mesh, path);
            assert_eq!(a.skins, [None, Some(SkinMaterial::Path(COATING.to_owned()))]);
            let sections: Vec<_> = (0..count).map(|i| {
                let mut section = SectionView::textured(original.clone(), None);
                section.tint[0] = i as f32;
                section
            }).collect();
            for unlit in [true, false] {
                a.lighting.unlit = unlit;
                let (drawn, lit) = static_actor_sections(&mut meshes, &source, &sections, &a);
                assert_eq!(lit.is_none(), unlit);
                assert_eq!(drawn.len(), count);
                for (i, section) in drawn.iter().enumerate() {
                    assert_eq!(section.tint[0].to_bits(), (i as f32).to_bits());
                    assert_eq!(indices(&meshes, &section.mesh), [0, 2, 1]);
                }
                assert_eq!(indices(&meshes, &original), [0, 1, 2]);
                a.scale.x = 1.0;
                let (ordinary, _) = static_actor_sections(&mut meshes, &source, &sections, &a);
                assert_eq!(indices(&meshes, &ordinary[0].mesh), [0, 1, 2]);
                a.scale.x = -1.0;
            }
        }
        assert!(latest_actor_looks(&mut reports).contains(&actor));
        assert!(reports[0].mesh.is_none() && reports[1].mesh.is_some());
        vm.call_native(setter, Some(actor), &mut [Value::Object(None)]).unwrap();
        assert_ne!(look, crate::actors::actor_look(&vm, actor));
        assert!(mesh_actor(&vm, actor).is_none());
        reports.push(report(mesh_actor(&vm, actor), true));
        assert!(latest_actor_looks(&mut reports).contains(&actor));
        assert!(reports.iter().all(|event| event.mesh.is_none()));
    }

    #[test]
    fn a_section_takes_projectors_only_while_its_actor_is_attached() {
        let (attached, other) = (ObjectId::from_index(1), ObjectId::from_index(2));
        let list: FxHashSet<ObjectId> = [attached].into_iter().collect();
        let follow = |actor, skeletal| FollowActor { actor, scale: p2_math::Vector::new(1.0, 1.0, 1.0), pre_pivot: p2_math::Vector::ZERO, skeletal };
        let skinned = follow(attached, Some((p2_math::Vector::new(1.0, 1.0, 1.0), p2_math::Vector::ZERO, p2_math::Rotator::default())));
        let none = FxHashSet::default();
        assert_eq!(projector_mesh_tag((Some(&skinned), None), &list, &none), decal_tag::ATTACHED);
        assert_eq!(projector_mesh_tag((Some(&follow(attached, None)), None), &list, &none), decal_tag::ATTACHED | decal_tag::STATIC_MESH);
        assert_eq!(projector_mesh_tag((Some(&follow(attached, None)), None), &list, &list), decal_tag::ATTACHED | decal_tag::STATIC_MESH | decal_tag::MOVER);
        assert_eq!(projector_mesh_tag((Some(&follow(other, None)), None), &list, &list), decal_tag::NO_PROJECTORS);
        assert_eq!(projector_mesh_tag((None, None), &list, &none), decal_tag::NO_PROJECTORS);
    }

    #[test]
    fn a_decal_moves_and_turns_with_its_mover() {
        let mover = ObjectId::from_index(1);
        let decal = Transform::from_xyz(12.0, 1.0, 0.0).with_scale(Vec3::new(4.0, 4.0, 2.0));
        let on_mover = MoverDecal::new(mover, Transform::from_xyz(10.0, 0.0, 0.0), decal);
        let turned = Transform::from_xyz(10.0, 5.0, 0.0).with_rotation(bevy::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let placed = on_mover.place(turned);
        assert!(placed.translation.abs_diff_eq(Vec3::new(10.0, 6.0, -2.0), 1e-4));
        assert!(placed.rotation.abs_diff_eq(turned.rotation, 1e-4));
        assert!(placed.scale.abs_diff_eq(decal.scale, 1e-4));
        assert!(on_mover.place(Transform::from_xyz(10.0, 0.0, 0.0)).translation.abs_diff_eq(decal.translation, 1e-4));
    }

    #[test]
    fn travel_retires_pending_sections_before_reusing_an_actor_and_mesh_key() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = load::tests::host();
        let world = app.world_mut();
        let (mut vm, actor) = mesh_fixture("scene-replacement");
        let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let mut previous = None;
        for path in [PANEL, "Props.OtherPanel", PANEL] {
            let mesh = vm.stub(path, STATIC_MESH_CLASS);
            assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
            let model = mesh_actor(&vm, actor).unwrap();
            let key = static_model_key(path, &model.skins);
            let (handle, mesh) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
            assert_ne!(previous.as_ref(), Some(&handle));
            let section = SectionView::textured(handle.clone(), None);
            let mut spawned = world.resource_mut::<SpawnedActors>();
            assert_eq!(spawned.pending(), 0);
            assert!(spawned.spawn_models.is_empty());
            spawned.spawn_models.insert(key.clone(), Some(SpawnModel::Static { mesh, sections: vec![section] }));
            let Some(SpawnModel::Static { sections, .. }) = &spawned.spawn_models[&key] else { panic!() };
            assert_eq!(sections[0].mesh, handle);
            previous = Some(handle);
            spawned.spawn_waiting.extend(SpawnedActor::new(actor, Some(model), None));
            spawned.spawn_builds.insert(key, ModelBuild { task: pool.spawn(std::future::pending()) });
            assert_eq!(spawned.pending(), 2);
            assert!(spawned.building());
            world.resource_mut::<Session>().pending = Some(PendingLoad {
                package: map_package(path),
                progress: Arc::default(),
                task: std::thread::spawn(|| Err(LoadFailed { error: LoadError::Panicked { package: PANEL.into() }, left: None })),
            });
            world.run_system_once(|mut session: ResMut<Session>, mut targets: SceneTargets| session.clear(&mut targets)).unwrap();
            assert!(world.resource::<Session>().loading().is_none());
            assert!(!world.resource::<SpawnedActors>().building());
        }
    }

    #[test]
    fn a_texture_build_stays_pending_after_it_finishes_until_it_is_taken_in() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<SpawnedActors>();
        assert_eq!(world.resource::<SpawnedActors>().pending(), 0);
        let pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let task = pool.spawn(async { std::thread::Result::<(Game, PendingAssets, Option<ActorTexture>)>::Err(Box::new(())) });
        let image = Assets::<Image>::default().reserve_handle();
        world.resource_mut::<SpawnedActors>().texture_builds.insert("Fx.Spark".to_owned(), TextureBuild { image, task });
        while world.resource::<SpawnedActors>().building() {
            std::thread::yield_now();
        }
        assert_eq!(world.resource::<SpawnedActors>().pending(), 1);
        world.resource_mut::<SpawnedActors>().texture_builds.clear();
        assert_eq!(world.resource::<SpawnedActors>().pending(), 0);
    }
}
