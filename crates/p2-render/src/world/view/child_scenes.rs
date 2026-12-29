use super::*;
use bevy::asset::{Asset, RenderAssetUsages};
use bevy::camera::primitives::Frustum;
use bevy::camera::visibility::{NoFrustumCulling, VisibilitySystems};
use bevy::camera::{ImageRenderTarget, RenderTarget, SubCameraView, Viewport};
use bevy::shape::ViewFrustum;
use bevy::ecs::change_detection::Ref;
use bevy::ecs::lifecycle::RemovedComponents;
use bevy::ecs::message::MessageReader;
use bevy::ecs::system::Local;
use bevy::ecs::world::EntityWorldMut;
use bevy::math::Mat4;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, DepthBiasState, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureFormat};
use bevy::shader::{Shader, ShaderRef};
use bevy::shape::Rectangle;
use p2_render_cpu::Plane;
use p2_handoff::{warp_clip_plane, warp_view};

use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::world::components::{CHILD_SCENE_LAYER, MIRRORED_LAYER, Mirrored, PORTAL_FILL_LAYER};
use crate::world::scene::WarpLinks;
use super::zone_culling::{move_draws, walk_view};

const CHILD_FILE: &str = "child_scene.wesl";
const CHILD_SHADER: Handle<Shader> = shader_handle(CHILD_FILE);
const OVER_THE_SURFACE: (i32, f32) = (16, 1.0);
const RECT_PAD: f32 = 2.0;
const WORLD_FAR: f32 = 500_000.0;
const FILL_PAD: f32 = 1.05;
const MAX_PORTALS: usize = 8;
pub(super) const SCENE_ORDER: isize = -1 - MAX_PORTALS as isize;
const MIRROR_ORDER: isize = SCENE_ORDER - 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalView {
    pub rect: [f32; 4],
    pub location: Vector,
    pub rotation: Rotator,
    pub fov: f32,
}

#[derive(Resource, Default)]
pub struct PortalViews(pub Vec<PortalView>);

#[derive(Component)]
struct PortalCamera;

#[derive(Component)]
struct PortalFill;

pub(crate) const MAX_CHILD_SCENES: usize = 8;

#[derive(Clone, Copy, Debug)]
pub enum Through {
    Warp { this_side: [Vector; 4], other_side: [Vector; 4] },
    Mirror { normal: Vector, d: f32 },
}

impl Through {
    fn shows_to(&self, eye: Vector) -> bool {
        match *self {
            Self::Warp { .. } => true,
            Self::Mirror { normal, d } => normal.dot(eye) > d,
        }
    }

    fn cut(&self, eye: Vector) -> (Vector, f32) {
        match *self {
            Self::Warp { other_side, .. } => warp_clip_plane(other_side, eye),
            Self::Mirror { normal, d } => (normal, d),
        }
    }
}

pub struct ChildView {
    pub through: Through,
    pub zone: u8,
    pub far_zone: u8,
    pub polygons: Vec<Vec<Vec3>>,
}

#[derive(Component)]
pub struct ChildScene {
    pub through: Through,
    pub(crate) zone: u8,
    pub(crate) far_zone: u8,
    pub min: Vec3,
    pub max: Vec3,
    pub(crate) points: Vec<Vec3>,
    pub(crate) material: Handle<ChildSceneMaterial>,
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct ChildCamera(pub Handle<Image>);

#[derive(Resource, Default)]
pub(crate) struct ChildSight(pub(crate) Vec<Entity>);

#[derive(Resource, Default)]
struct ChildCameras(Vec<Entity>);

#[derive(Resource)]
pub(super) struct PendingChildScenes(pub(super) Vec<ChildView>);

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct ChildSceneMaterial {
    #[texture(0)]
    #[sampler(1)]
    far_side: Handle<Image>,
    #[uniform(2)]
    mirrored: u32,
}

impl Material for ChildSceneMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(CHILD_SHADER)
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if let Some(depth) = descriptor.depth_stencil.as_mut() {
            depth.bias = DepthBiasState { constant: OVER_THE_SURFACE.0, slope_scale: OVER_THE_SURFACE.1, clamp: 0.0 };
        }
        Ok(())
    }
}

pub(super) struct ChildScenePlugin;

impl Plugin for ChildScenePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChildSight>()
            .init_resource::<ChildCameras>()
            .init_resource::<PortalViews>()
            .add_message::<WarpLinks>()
            .add_systems(Update, spawn_child_scenes.after(MainViewSystems::Apply).before(SceneViewSystems::Zones))
            .add_systems(Update, relink_warps.after(spawn_child_scenes).before(SceneViewSystems::Zones))
            .add_systems(Update, (aim_child_cameras, aim_portal_cameras).after(SceneViewSystems::Zones).in_set(MainViewSystems::Camera))
            .add_systems(PostUpdate, mirrored_draws.before(VisibilitySystems::CheckVisibility))
            .add_systems(PostUpdate, child_frusta.after(VisibilitySystems::UpdateFrusta).before(VisibilitySystems::CheckVisibility));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [CHILD_FILE]);
        app.add_plugins((MaterialPlugin::<ChildSceneMaterial>::default(), ExtractComponentPlugin::<ChildCamera>::default()));
    }
}

fn child_camera(image: Handle<Image>) -> impl Bundle {
    (
        Camera3d::default(),
        plain_output(),
        Camera { is_active: false, order: MIRROR_ORDER, ..Default::default() },
        RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor: 1.0 }),
        Projection::Perspective(PerspectiveProjection { near: NEAR_CLIPPING_PLANE, far: WORLD_FAR, ..Default::default() }),
        Transform::default(),
        RenderLayers::layer(0),
        crate::world::world_pass::WorldCamera,
        world_clusters(),
        DistanceFog { color: Color::NONE, ..Default::default() },
        AmbientLight { affects_lightmapped_meshes: false, ..Default::default() },
        ShadowFilteringMethod::default(),
        ChildCamera(image),
        MapModel,
    )
}

fn fan(polygons: &[Vec<Vec3>]) -> Vec<[f32; 3]> {
    polygons
        .iter()
        .filter_map(|polygon| polygon.split_first())
        .flat_map(|(&first, rest)| rest.windows(2).flat_map(move |pair| [first, pair[0], pair[1]].map(<[f32; 3]>::from)))
        .collect()
}

fn spawn_child_scenes(
    mut commands: Commands,
    pending: Option<ResMut<PendingChildScenes>>,
    shown: Res<ShownScene>,
    mut pool: ResMut<ChildCameras>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Option<ResMut<Assets<ChildSceneMaterial>>>,
) {
    let (Some(mut pending), Some(mut materials)) = (pending.filter(|pending| !pending.0.is_empty()), materials) else { return };
    let unused = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
    pool.0 = (0..MAX_CHILD_SCENES)
        .map(|_| {
            let image = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
            commands.spawn(child_camera(image)).id()
        })
        .collect();
    for child in std::mem::take(&mut pending.0) {
        let points: Vec<Vec3> = child.polygons.iter().flatten().map(|&point| point + shown.origin).collect();
        let Some((min, max)) = points.iter().fold(None, |bounds: Option<(Vec3, Vec3)>, &point| {
            Some(bounds.map_or((point, point), |(min, max)| (min.min(point), max.max(point))))
        }) else {
            continue;
        };
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, fan(&child.polygons))
            .with_computed_flat_normals();
        let mirrored = u32::from(matches!(child.through, Through::Mirror { .. }));
        let material = materials.add(ChildSceneMaterial { far_side: unused.clone(), mirrored });
        commands.spawn((
            MapModel,
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(shown.origin),
            Visibility::Hidden,
            RenderLayers::layer(CHILD_SCENE_LAYER),
            ChildScene { through: child.through, zone: child.zone, far_zone: child.far_zone, min, max, points, material },
        ));
    }
}

fn relink_warps(mut messages: MessageReader<WarpLinks>, mut scenes: Query<&mut ChildScene>) {
    let Some(WarpLinks(links)) = messages.read().last() else { return };
    for mut scene in &mut scenes {
        let Through::Warp { .. } = scene.through else { continue };
        if let Some(link) = links.iter().find(|link| link.zone == scene.zone) {
            scene.through = Through::Warp { this_side: link.this_side, other_side: link.other_side };
            scene.far_zone = link.far_zone;
        }
    }
}

fn to_unreal(point: Vec3, origin: Vec3) -> Vector {
    Vector::from(to_bevy(point - origin))
}

fn bevy_plane((normal, d): (Vector, f32), origin: Vec3) -> (Vec3, f32) {
    let normal = Vec3::from(to_bevy(normal));
    (normal, d + normal.dot(origin))
}

pub(super) fn warped_eye(this_side: [Vector; 4], other_side: [Vector; 4], origin: Vec3, eye: &Transform) -> Transform {
    let place = |point: Vector| warp_view(this_side, other_side, point, Rotator::default()).0;
    let base = place(Vector::ZERO);
    let turn = |direction: Vec3| Vec3::from(to_bevy(place(Vector::from(to_bevy(direction))) - base));
    let position = Vec3::from(to_bevy(place(to_unreal(eye.translation, origin)))) + origin;
    Transform::from_translation(position).looking_to(turn(*eye.forward()), turn(*eye.up()))
}

fn mirrored_eye(plane: (Vector, f32), origin: Vec3, eye: &Transform) -> Transform {
    let (normal, d) = bevy_plane(plane, origin);
    let reflect = |direction: Vec3| direction - 2.0 * normal.dot(direction) * normal;
    let position = eye.translation - 2.0 * (normal.dot(eye.translation) - d) * normal;
    Transform::from_translation(position).looking_to(reflect(*eye.forward()), reflect(*eye.up()))
}

pub(super) fn child_eye(through: &Through, origin: Vec3, eye: &Transform) -> Transform {
    match *through {
        Through::Warp { this_side, other_side } => warped_eye(this_side, other_side, origin, eye),
        Through::Mirror { normal, d } => mirrored_eye((normal, d), origin, eye),
    }
}

fn view_clip_plane(through: &Through, origin: Vec3, placed: &Transform) -> Vec4 {
    let (normal, d) = bevy_plane(through.cut(to_unreal(placed.translation, origin)), origin);
    let view = placed.compute_affine().inverse();
    let point = view.transform_point3(normal * d / normal.length_squared());
    let normal = view.transform_vector3(normal).normalize_or_zero();
    normal.extend(-normal.dot(point))
}

fn screen_rect(points: &[Vec3], eye: &Transform, clip_from_view: Mat4, size: UVec2) -> Option<(UVec2, UVec2)> {
    if points.is_empty() || size.min_element() == 0 {
        return None;
    }
    let clip_from_world = clip_from_view * eye.to_matrix().inverse();
    let (mut low, mut high) = (Vec2::MAX, Vec2::MIN);
    for &point in points {
        let clip = clip_from_world * point.extend(1.0);
        if !clip.is_finite() || clip.w <= f32::EPSILON {
            return None;
        }
        let pixel = Vec2::new(clip.x / clip.w + 1.0, 1.0 - clip.y / clip.w) * 0.5 * size.as_vec2();
        (low, high) = (low.min(pixel), high.max(pixel));
    }
    let low = (low - RECT_PAD).floor().clamp(Vec2::ZERO, (size - UVec2::ONE).as_vec2());
    let high = (high + RECT_PAD).ceil().clamp(low + 1.0, size.as_vec2());
    Some((low.as_uvec2(), (high - low).as_uvec2()))
}

/// Bevy builds a frustum from the projection without the sub view, so an off-centre rectangle would cull wrongly.
fn child_frusta(mut cameras: Query<(&Camera, &GlobalTransform, &Projection, &mut Frustum), With<ChildCamera>>) {
    for (camera, transform, projection, mut frustum) in &mut cameras {
        if camera.is_active && camera.sub_camera_view.is_some() {
            let clip_from_world = camera.clip_from_view() * transform.affine().inverse();
            *frustum = Frustum(ViewFrustum::from_clip_from_world_custom_far(&clip_from_world, &transform.translation(), &transform.back(), projection.far()));
        }
    }
}

/// Runs every frame at apply time: zone layering can put layer 0 back on a draw in the same sync point.
fn mirrored_draws(mut commands: Commands, mirrored: Query<Entity, With<Mirrored>>, mut unmirrored: RemovedComponents<Mirrored>) {
    let roots: Vec<Entity> = mirrored.iter().collect();
    if !roots.is_empty() {
        commands.queue(move |world: &mut bevy::ecs::world::World| {
            for root in roots {
                move_draws(world, root, 0, MIRRORED_LAYER);
            }
        });
    }
    for entity in unmirrored.read() {
        commands.entity(entity).queue_silenced(move |mut entity: EntityWorldMut| {
            let root = entity.id();
            entity.world_scope(|world| move_draws(world, root, MIRRORED_LAYER, 0));
        });
    }
}

pub(super) fn shows_to(scene: &ChildScene, eye: &Transform, origin: Vec3) -> bool {
    scene.through.shows_to(to_unreal(eye.translation, origin))
}

pub(super) fn far_walk_view(scene: &ChildScene, eye: &Transform, projection: &Projection, origin: Vec3) -> (Vector, Vec<Plane>) {
    let placed = child_eye(&scene.through, origin, eye);
    let at = to_unreal(placed.translation, origin);
    let (normal, d) = scene.through.cut(at);
    let mut planes = walk_view(&placed, projection, origin);
    planes.push(Plane { normal, d });
    (at, planes)
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn aim_child_cameras(
    view: Res<MainView>,
    shown: Res<ShownScene>,
    sight: Res<ChildSight>,
    pool: Res<ChildCameras>,
    mut scenes: Query<(Entity, &ChildScene, &mut Visibility)>,
    eyes: Query<(&Camera, &Transform, &Projection, Ref<RenderLayers>, Ref<DistanceFog>, Option<&crate::post::resolution::ScaledScene>), (With<SceneView>, Without<ChildCamera>)>,
    mut cameras: Query<(&mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &mut DistanceFog, &ChildCamera), Without<SceneView>>,
    (mut images, mut materials): (ResMut<Assets<Image>>, Option<ResMut<Assets<ChildSceneMaterial>>>),
) {
    if pool.0.is_empty() && scenes.is_empty() {
        return;
    }
    let eye = eyes.iter().find(|(camera, ..)| camera.is_active);
    let size = eye.as_ref().and_then(|(.., scaled)| scaled.map(|scene| scene.size))
        .or_else(|| view.bevy_viewport().map(|viewport| viewport.physical_size))
        .filter(|size| size.min_element() > 0);
    let aim = eye.zip(size);
    for (slot, &camera) in pool.0.iter().enumerate() {
        let Ok((mut camera, mut transform, mut projection, mut layers, mut fog, ChildCamera(image))) = cameras.get_mut(camera) else { continue };
        let scene = sight.0.get(slot).and_then(|&entity| scenes.get(entity).ok()).filter(|_| aim.is_some());
        let turned_on = !camera.is_active && scene.is_some();
        if camera.is_active != scene.is_some() {
            camera.is_active = scene.is_some();
        }
        let (Some((_, scene, _)), Some(((_, eye, eye_projection, eye_layers, eye_fog, _), size))) = (scene, aim.as_ref()) else { continue };
        let placed = child_eye(&scene.through, shown.origin, eye);
        transform.set_if_neq(placed);
        if turned_on || eye_layers.is_changed() {
            layers.set_if_neq(far_layers(eye_layers));
        }
        if turned_on || eye_fog.is_changed() {
            *fog = DistanceFog::clone(eye_fog);
        }
        let rect = screen_rect(&scene.points, eye, eye_projection.get_clip_from_view(), *size);
        let (at, part) = match (rect, scene.through) {
            (Some((at, part)), Through::Mirror { .. }) => (UVec2::new(size.x - at.x - part.x, at.y), part),
            (Some(rect), Through::Warp { .. }) => rect,
            (None, _) => (UVec2::ZERO, *size),
        };
        let sub = SubCameraView { full_size: *size, offset: at.as_vec2(), size: part };
        if camera.sub_camera_view != Some(sub) {
            camera.sub_camera_view = Some(sub);
            camera.viewport = Some(Viewport { physical_position: at, physical_size: part, ..Default::default() });
        }
        if let Projection::Perspective(lens) = eye_projection {
            let wanted = PerspectiveProjection { near_clip_plane: view_clip_plane(&scene.through, shown.origin, &placed), ..lens.clone() };
            let same = matches!(&*projection, Projection::Perspective(now) if now.fov == wanted.fov
                && now.near == wanted.near
                && now.far == wanted.far
                && now.near_clip_plane == wanted.near_clip_plane);
            if !same {
                *projection = Projection::Perspective(wanted);
            }
        }
        let resized = images.get(image).is_some_and(|target| target.size() != *size)
            && images.get_mut(image).map(|mut target| target.resize(Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 })).is_some();
        let Some(materials) = materials.as_mut() else { continue };
        if (resized || materials.get(&scene.material).is_some_and(|material| material.far_side != *image))
            && let Some(mut material) = materials.get_mut(&scene.material)
        {
            material.far_side = image.clone();
        }
    }
    let live = if aim.is_some() { &sight.0[..sight.0.len().min(pool.0.len())] } else { &[] };
    for (entity, _, mut visibility) in &mut scenes {
        visibility.set_if_neq(if live.contains(&entity) { Visibility::Inherited } else { Visibility::Hidden });
    }
}

fn far_layers(eye: &RenderLayers) -> RenderLayers {
    eye.clone().without(CHILD_SCENE_LAYER).with(MIRRORED_LAYER)
}

pub(super) fn portal_eye(portal: &PortalView, origin: Vec3, area: &Viewport) -> Option<(Transform, PerspectiveProjection, Viewport)> {
    if !portal.rect.iter().all(|v| v.is_finite()) || !(portal.fov > 0.0 && portal.fov < 180.0) {
        return None;
    }
    let full = area.physical_size.as_vec2();
    let [left, top, width, height] = portal.rect;
    let corner = |x: f32, y: f32| (Vec2::new(x, y) * full).round().clamp(Vec2::ZERO, full).as_uvec2();
    let (low, high) = (corner(left, top), corner(left + width, top + height));
    let size = high.saturating_sub(low);
    if size.min_element() == 0 {
        return None;
    }
    let aspect = size.x as f32 / size.y as f32;
    let lens = PerspectiveProjection { fov: crate::world::modern_view::vertical_fov(portal.fov, aspect), aspect_ratio: aspect, near: NEAR_CLIPPING_PLANE, far: WORLD_FAR, ..Default::default() };
    let eye = SceneView::look_from(portal.location, portal.rotation, origin);
    let viewport = Viewport { physical_position: area.physical_position + low, physical_size: size, ..Default::default() };
    Some((Transform::from_translation(eye.position).with_rotation(eye.rotation), lens, viewport))
}

fn portal_order(drawn: usize) -> isize {
    SCENE_ORDER + 1 + drawn.min(MAX_PORTALS - 1) as isize
}

fn portal_layers(eye: &RenderLayers) -> RenderLayers {
    far_layers(eye).with(PORTAL_FILL_LAYER)
}

fn fill_place(lens: &PerspectiveProjection) -> Transform {
    let high = 2.0 * lens.far * (lens.fov / 2.0).tan() * FILL_PAD;
    Transform::from_xyz(0.0, 0.0, -lens.far).with_scale(Vec3::new(high * lens.aspect_ratio, high, 1.0))
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn aim_portal_cameras(
    mut commands: Commands,
    portals: Res<PortalViews>,
    view: Res<MainView>,
    shown: Res<ShownScene>,
    eyes: Query<(&Camera, Ref<RenderLayers>, Ref<DistanceFog>), (With<SceneView>, Without<PortalCamera>)>,
    mut cameras: Query<(Entity, &mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &mut DistanceFog, Option<&Children>), (With<PortalCamera>, Without<SceneView>, Without<PortalFill>)>,
    mut fills: Query<&mut Transform, (With<PortalFill>, Without<PortalCamera>)>,
    assets: (Option<ResMut<Assets<Mesh>>>, Option<ResMut<Assets<StandardMaterial>>>),
    mut fill_look: Local<Option<(Handle<Mesh>, Handle<StandardMaterial>)>>,
) {
    let eye = eyes.iter().next().filter(|(camera, ..)| camera.is_active);
    let area = eye.as_ref().and_then(|_| view.bevy_viewport());
    let mut placed = portals.0.iter().filter_map(|portal| portal_eye(portal, shown.origin, area.as_ref()?)).enumerate().peekable();
    for (entity, mut camera, mut transform, mut projection, mut layers, mut fog, children) in &mut cameras {
        let (Some((drawn, (at, lens, viewport))), Some((_, eye_layers, eye_fog))) = (placed.next(), &eye) else {
            commands.entity(entity).despawn();
            continue;
        };
        if camera.order != portal_order(drawn) {
            camera.order = portal_order(drawn);
        }
        for &child in children.into_iter().flatten() {
            if let Ok(mut fill) = fills.get_mut(child) {
                fill.set_if_neq(fill_place(&lens));
            }
        }
        transform.set_if_neq(at);
        if !matches!(&*projection, Projection::Perspective(now) if now.fov == lens.fov && now.aspect_ratio == lens.aspect_ratio) {
            *projection = Projection::Perspective(lens);
        }
        if camera.viewport.as_ref().is_none_or(|now| now.physical_position != viewport.physical_position || now.physical_size != viewport.physical_size) {
            camera.viewport = Some(viewport);
        }
        if eye_layers.is_changed() {
            layers.set_if_neq(portal_layers(eye_layers));
        }
        if eye_fog.is_changed() {
            *fog = DistanceFog::clone(eye_fog);
        }
    }
    let Some((_, eye_layers, eye_fog)) = &eye else { return };
    if placed.peek().is_none() { return; }
    if fill_look.is_none()
        && let (Some(mut meshes), Some(mut materials)) = assets
    {
        let black = StandardMaterial { base_color: Color::BLACK, unlit: true, fog_enabled: false, ..Default::default() };
        *fill_look = Some((meshes.add(Rectangle::new(1.0, 1.0)), materials.add(black)));
    }
    for (drawn, (at, lens, viewport)) in placed {
        let fill = fill_place(&lens);
        let camera = commands
            .spawn(child_camera(Handle::default()))
            .insert((
                Camera { order: portal_order(drawn), viewport: Some(viewport), clear_color: ClearColorConfig::None, ..Default::default() },
                RenderTarget::default(),
                at,
                Projection::Perspective(lens),
                portal_layers(eye_layers),
                DistanceFog::clone(eye_fog),
                PortalCamera,
            ))
            .id();
        if let Some((mesh, material)) = fill_look.as_ref() {
            let layer = RenderLayers::layer(PORTAL_FILL_LAYER);
            commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), fill, layer, NoFrustumCulling, PortalFill, ChildOf(camera)));
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/child_scenes.rs"]
mod tests;
