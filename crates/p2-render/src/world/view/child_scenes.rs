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
mod tests {
    use super::*;

    fn frame(origin: [f32; 3], x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> [Vector; 4] {
        [origin.into(), x.into(), y.into(), z.into()]
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    fn scene(through: Through) -> ChildScene {
        ChildScene { through, zone: 1, far_zone: 2, min: Vec3::ZERO, max: Vec3::ZERO, points: Vec::new(), material: Handle::default() }
    }

    #[test]
    fn a_pooled_mirror_stops_on_a_hidden_main_camera_or_lost_surface() {
        let mut app = App::new();
        app.init_resource::<ShownScene>().init_resource::<ChildSight>().init_resource::<Assets<Image>>()
            .insert_resource(MainView { viewport: Some((UVec2::ZERO, UVec2::new(800, 600))), ..Default::default() })
            .add_systems(Update, aim_child_cameras);
        let eye = app.world_mut().spawn((SceneView::default(), Camera3d::default(), Transform::from_xyz(0.0, 0.0, 100.0), RenderLayers::default(), DistanceFog::default())).id();
        let mirror = app.world_mut().spawn((scene(Through::Mirror { normal: Vector::new(0.0, 1.0, 0.0), d: 0.0 }), Visibility::default())).id();
        let camera = app.world_mut().spawn(child_camera(Handle::default())).id();
        app.insert_resource(ChildCameras(vec![camera]));
        app.world_mut().resource_mut::<ChildSight>().0.push(mirror);
        let active = |app: &App| app.world().get::<Camera>(camera).unwrap().is_active;
        app.update();
        assert!(active(&app));
        app.world_mut().get_mut::<Camera>(eye).unwrap().is_active = false;
        app.update();
        assert!(!active(&app));
        assert_eq!(*app.world().get::<Visibility>(mirror).unwrap(), Visibility::Hidden);
        app.world_mut().get_mut::<Camera>(eye).unwrap().is_active = true;
        app.update();
        assert!(active(&app));
        app.world_mut().entity_mut(mirror).despawn();
        app.update();
        assert!(!active(&app));
    }

    #[test]
    fn the_surface_rectangle_draws_its_pixels_where_the_full_view_would() {
        use bevy::camera::CameraProjection;
        let size = UVec2::new(1600, 900);
        let lens = PerspectiveProjection { fov: 1.2, aspect_ratio: 16.0 / 9.0, near: 1.0, ..Default::default() };
        let eye = Transform::from_xyz(3.0, 1.0, 2.0).looking_to(Vec3::new(0.2, -0.1, -1.0), Vec3::Y);
        let points = [[-2.0, 0.0, -20.0], [3.0, 0.5, -25.0], [0.5, 4.0, -18.0]].map(Vec3::from);
        let (at, part) = screen_rect(&points, &eye, lens.get_clip_from_view(), size).expect("in front of the eye");
        assert!(part.x < size.x / 2 && part.y < size.y / 2, "{at} {part}");
        let sub = lens.get_clip_from_view_for_sub(&SubCameraView { full_size: size, offset: at.as_vec2(), size: part });
        let pixel = |clip_from_view: Mat4, area: Vec2, point: Vec3| {
            let clip = clip_from_view * eye.to_matrix().inverse() * point.extend(1.0);
            Vec2::new(clip.x / clip.w + 1.0, 1.0 - clip.y / clip.w) * 0.5 * area
        };
        for point in points {
            let full = pixel(lens.get_clip_from_view(), size.as_vec2(), point);
            let within = pixel(sub, part.as_vec2(), point);
            assert!((full - (within + at.as_vec2())).length() < 0.01, "{full} {within}");
            assert!(within.cmpge(Vec2::ZERO).all() && within.cmple(part.as_vec2()).all(), "{within}");
        }
        let behind = [points[0], eye.translation - *eye.forward()];
        assert_eq!(screen_rect(&behind, &eye, lens.get_clip_from_view(), size), None);
    }

    #[test]
    fn a_mirrored_model_draws_only_in_child_scenes_until_unmarked() {
        use crate::world::components::CASTER_LAYER;
        let mut world = bevy::ecs::world::World::new();
        let model = world.spawn(Mirrored).id();
        let draw = world.spawn((RenderLayers::from_layers(&[0, CASTER_LAYER]), ChildOf(model))).id();
        let system = world.register_system(mirrored_draws);
        world.run_system(system).expect("runs");
        assert_eq!(world.get::<RenderLayers>(draw), Some(&RenderLayers::from_layers(&[MIRRORED_LAYER, CASTER_LAYER])));
        world.entity_mut(model).remove::<Mirrored>();
        world.run_system(system).expect("runs");
        assert_eq!(world.get::<RenderLayers>(draw), Some(&RenderLayers::from_layers(&[0, CASTER_LAYER])));
    }

    #[test]
    fn an_eye_through_a_portal_to_itself_stays_put() {
        let side = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let origin = Vec3::new(3.0, 4.0, 5.0);
        let eye = Transform::from_translation(Vec3::new(90.0, 7.0, -5.0)).looking_to(Vec3::new(1.0, 0.2, 0.3), Vec3::Y);
        let warped = warped_eye(side, side, origin, &eye);
        assert!(near(warped.translation, eye.translation), "{warped:?}");
        assert!(near(*warped.forward(), *eye.forward()) && near(*warped.up(), *eye.up()), "{warped:?}");
    }

    #[test]
    fn the_eye_moves_and_turns_as_an_actor_warps() {
        let here = frame([100.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let there = frame([500.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let origin = Vec3::new(-8.0, 2.0, 1.0);
        let start = SceneView::look_from([90.0, 0.0, 0.0].into(), Rotator::default(), origin);
        let eye = Transform::from_translation(start.position).with_rotation(start.rotation);
        let warped = warped_eye(here, there, origin, &eye);
        assert!(near(warped.translation, Vec3::from(to_bevy([500.0, -10.0, 0.0])) + origin), "{warped:?}");
        assert!(near(*warped.forward(), Vec3::from(to_bevy([0.0, 1.0, 0.0]))), "{warped:?}");
        assert!(near(*warped.up(), Vec3::Y), "{warped:?}");
    }

    #[test]
    fn a_portal_straight_ahead_is_a_plain_near_plane_at_its_distance() {
        let side = frame([0.0, -10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        let plane = view_clip_plane(&Through::Warp { this_side: side, other_side: side }, Vec3::ZERO, &Transform::default());
        assert!((plane - Vec4::new(0.0, 0.0, -1.0, -10.0)).length() < 1e-4, "{plane}");
    }

    #[test]
    fn the_view_plane_keeps_only_what_lies_beyond_the_portal() {
        let side = frame([40.0, 30.0, 20.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let origin = Vec3::new(5.0, -6.0, 7.0);
        let at = |point: [f32; 3]| Vec3::from(to_bevy(point)) + origin;
        for (eye, before, beyond) in [([0.0, 25.0, 30.0], [30.0, 30.0, 20.0], [60.0, 10.0, 20.0]), ([90.0, 20.0, 10.0], [50.0, 30.0, 25.0], [10.0, 35.0, 20.0])] {
            let eye = Transform::from_translation(at(eye)).looking_at(at([40.0, 30.0, 20.0]), Vec3::Y);
            let plane = view_clip_plane(&Through::Warp { this_side: side, other_side: side }, origin, &eye);
            let view = eye.compute_affine().inverse();
            let side_of = |point: [f32; 3]| plane.dot(view.transform_point3(at(point)).extend(1.0));
            assert!((plane.truncate().length() - 1.0).abs() < 1e-4);
            assert!(plane.w < 0.0, "the eye must be on the clipped side: {plane}");
            assert!(side_of(before) < 0.0 && side_of(beyond) > 0.0, "{plane}");
        }
    }

    #[test]
    fn the_far_walk_starts_at_the_warped_eye_and_keeps_only_the_far_side() {
        let here = frame([100.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let there = frame([500.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let portal = scene(Through::Warp { this_side: here, other_side: there });
        let start = SceneView::look_from([90.0, 0.0, 0.0].into(), Rotator::default(), Vec3::ZERO);
        let eye = Transform::from_translation(start.position).with_rotation(start.rotation);
        let (at, planes) = far_walk_view(&portal, &eye, &Projection::Perspective(PerspectiveProjection::default()), Vec3::ZERO);
        let off = at - Vector::new(490.0, 0.0, 0.0);
        assert!(off.dot(off) < 1e-4, "{at:?}");
        let cut = planes.last().expect("the portal's cut");
        let side_of = |point: [f32; 3]| cut.normal.dot(point.into()) - cut.d;
        assert!(side_of([490.0, 0.0, 0.0]) < 0.0 && side_of([450.0, 5.0, 0.0]) < 0.0 && side_of([600.0, 5.0, 0.0]) > 0.0);
    }

    #[test]
    fn a_mirror_puts_the_eye_behind_it_looking_back_and_keeps_the_room_in_front() {
        let wall = (Vector::new(1.0, 0.0, 0.0), 100.0);
        let origin = Vec3::new(3.0, -2.0, 6.0);
        let at = |point: [f32; 3]| Vec3::from(to_bevy(point)) + origin;
        let eye = Transform::from_translation(at([160.0, 20.0, 10.0])).looking_at(at([100.0, 0.0, 0.0]), Vec3::Y);
        let mirrored = mirrored_eye(wall, origin, &eye);
        assert!(near(mirrored.translation, at([40.0, 20.0, 10.0])), "{mirrored:?}");
        let flip = |direction: Vec3| Vec3::new(-direction.x, direction.y, direction.z);
        assert!(near(*mirrored.forward(), flip(*eye.forward())) && near(*mirrored.up(), flip(*eye.up())), "{mirrored:?}");
        let plane = view_clip_plane(&Through::Mirror { normal: wall.0, d: wall.1 }, origin, &mirrored);
        let view = mirrored.compute_affine().inverse();
        let side_of = |point: [f32; 3]| plane.dot(view.transform_point3(at(point)).extend(1.0));
        assert!(side_of([130.0, 5.0, 0.0]) > 0.0 && side_of([70.0, 5.0, 0.0]) < 0.0, "{plane}");
    }

    #[test]
    fn a_mirror_seen_from_behind_shows_nothing() {
        let mirror = scene(Through::Mirror { normal: Vector::new(0.0, 0.0, 1.0), d: 50.0 });
        let from = |z: f32| Transform::from_translation(Vec3::from(to_bevy([0.0, 0.0, z])));
        assert!(shows_to(&mirror, &from(80.0), Vec3::ZERO) && !shows_to(&mirror, &from(20.0), Vec3::ZERO));
    }

    #[test]
    fn the_mirror_walk_starts_behind_the_mirror_and_keeps_its_front() {
        let mirror = scene(Through::Mirror { normal: Vector::new(0.0, 1.0, 0.0), d: -30.0 });
        let eye = Transform::from_translation(Vec3::from(to_bevy([0.0, 10.0, 0.0]))).looking_to(Vec3::from(to_bevy([0.0, -1.0, 0.0])), Vec3::Y);
        let (at, planes) = far_walk_view(&mirror, &eye, &Projection::Perspective(PerspectiveProjection::default()), Vec3::ZERO);
        let off = at - Vector::new(0.0, -70.0, 0.0);
        assert!(off.dot(off) < 1e-4, "{at:?}");
        let cut = planes.last().expect("the mirror's cut");
        let side_of = |point: [f32; 3]| cut.normal.dot(point.into()) - cut.d;
        assert!(side_of([0.0, 0.0, 0.0]) > 0.0 && side_of([0.0, -50.0, 0.0]) < 0.0);
    }

    #[test]
    fn a_portal_draws_into_its_share_of_the_game_view_at_its_own_angle() {
        let area = Viewport { physical_position: UVec2::new(100, 0), physical_size: UVec2::new(1000, 800), ..Default::default() };
        let portal = |rect: [f32; 4]| PortalView { rect, location: Vector::ZERO, rotation: Rotator::default(), fov: 90.0 };
        let Some((_, lens, viewport)) = portal_eye(&portal([0.5, 0.25, 0.25, 0.25]), Vec3::ZERO, &area) else { panic!("on screen") };
        assert_eq!((viewport.physical_position, viewport.physical_size), (UVec2::new(600, 200), UVec2::new(250, 200)));
        assert!((lens.fov - 2.0 * (1.0f32 / 1.25).atan()).abs() < 1e-5, "{}", lens.fov);
        let Some((_, _, clipped)) = portal_eye(&portal([0.9, 0.0, 0.5, 0.5]), Vec3::ZERO, &area) else { panic!("partly on screen") };
        assert_eq!((clipped.physical_position, clipped.physical_size), (UVec2::new(1000, 0), UVec2::new(100, 400)));
        assert!(portal_eye(&portal([1.2, 0.0, 0.5, 0.5]), Vec3::ZERO, &area).is_none());
        assert!(portal_eye(&portal([f32::NAN, 0.0, 0.5, 0.5]), Vec3::ZERO, &area).is_none());
        let mut invalid = portal([0.0, 0.0, 1.0, 1.0]);
        for fov in [f32::NAN, 0.0, 180.0] {
            invalid.fov = fov;
            assert!(portal_eye(&invalid, Vec3::ZERO, &area).is_none());
        }
    }

    #[test]
    fn portals_draw_in_call_order_between_the_scene_view_and_the_overlays() {
        assert!(MIRROR_ORDER < SCENE_ORDER && SCENE_ORDER < portal_order(0));
        let orders: Vec<isize> = (0..MAX_PORTALS).map(portal_order).collect();
        assert!(orders.windows(2).all(|pair| pair[0] < pair[1]), "{orders:?}");
        assert_eq!(portal_order(MAX_PORTALS + 3), portal_order(MAX_PORTALS - 1));
        assert!(portal_order(MAX_PORTALS - 1) < 1);
    }

    #[test]
    fn the_portal_fill_covers_the_whole_view_at_its_far_end() {
        let lens = PerspectiveProjection { fov: 1.2, aspect_ratio: 2.0, near: 1.0, far: WORLD_FAR, ..Default::default() };
        let fill = fill_place(&lens);
        let reach = lens.far * (lens.fov / 2.0).tan();
        assert!((fill.translation.z + lens.far).abs() < 1e-3);
        assert!(fill.scale.y / 2.0 > reach && fill.scale.x / 2.0 > reach * lens.aspect_ratio, "{:?}", fill.scale);
    }

    #[test]
    fn portal_polygons_fan_into_triangles() {
        let square = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let triangles = fan(&[square, vec![Vec3::Z]]);
        assert_eq!(triangles, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    }
}
