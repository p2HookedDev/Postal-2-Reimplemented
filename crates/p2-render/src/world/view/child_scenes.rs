use super::*;
use bevy::asset::{Asset, RenderAssetUsages};
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::ecs::change_detection::Ref;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, DepthBiasState, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureFormat};
use bevy::shader::{Shader, ShaderRef};
use p2_render_cpu::Plane;
use p2_vm::{warp_clip_plane, warp_view};

use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::world::components::CHILD_SCENE_LAYER;
use super::zone_culling::walk_view;

const CHILD_FILE: &str = "child_scene.wesl";
const CHILD_SHADER: Handle<Shader> = shader_handle(CHILD_FILE);
const OVER_THE_SURFACE: (i32, f32) = (16, 1.0);

/// Retail's stencil allows 8 child scenes a frame, the sky's among them.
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
    pub zone: u8,
    pub far_zone: u8,
    pub min: Vec3,
    pub max: Vec3,
    pub material: Handle<ChildSceneMaterial>,
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct ChildCamera(pub Handle<Image>);

#[derive(Resource, Default)]
pub(super) struct ChildSight(pub(super) Vec<Entity>);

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
            .add_systems(Update, spawn_child_scenes.after(MainViewSystems::Apply).before(SceneViewSystems::Zones))
            .add_systems(Update, aim_child_cameras.after(SceneViewSystems::Zones).in_set(MainViewSystems::Camera));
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
        Camera { is_active: false, order: -2, ..Default::default() },
        RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor: 1.0 }),
        Projection::Perspective(PerspectiveProjection { near: NEAR_CLIPPING_PLANE, far: 500_000.0, ..Default::default() }),
        Transform::default(),
        RenderLayers::layer(0),
        crate::world::world_pass::WorldCamera,
        world_clusters(),
        DistanceFog { color: Color::NONE, ..Default::default() },
        AmbientLight { affects_lightmapped_meshes: false, ..Default::default() },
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
        let Some((min, max)) = child.polygons.iter().flatten().map(|&point| point + shown.origin).fold(None, |bounds: Option<(Vec3, Vec3)>, point| {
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
            ChildScene { through: child.through, zone: child.zone, far_zone: child.far_zone, min, max, material },
        ));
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

/// A camera keeps a right-handed frame, so the reflected eye sees the image flipped; the material flips it back.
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
    eyes: Query<(&Transform, &Projection, Ref<RenderLayers>, Ref<DistanceFog>), (With<SceneView>, Without<ChildCamera>)>,
    mut cameras: Query<(&mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &mut DistanceFog, &ChildCamera), Without<SceneView>>,
    (mut images, mut materials): (ResMut<Assets<Image>>, Option<ResMut<Assets<ChildSceneMaterial>>>),
) {
    if scenes.is_empty() {
        return;
    }
    let eye = eyes.iter().next();
    let size = view.bevy_viewport().map(|viewport| viewport.physical_size).filter(|size| size.min_element() > 0);
    let aim = eye.zip(size);
    for (slot, &camera) in pool.0.iter().enumerate() {
        let Ok((mut camera, mut transform, mut projection, mut layers, mut fog, ChildCamera(image))) = cameras.get_mut(camera) else { continue };
        let scene = sight.0.get(slot).and_then(|&entity| scenes.get(entity).ok()).filter(|_| aim.is_some());
        let turned_on = !camera.is_active && scene.is_some();
        if camera.is_active != scene.is_some() {
            camera.is_active = scene.is_some();
        }
        let (Some((_, scene, _)), Some(((eye, eye_projection, eye_layers, eye_fog), size))) = (scene, aim.as_ref()) else { continue };
        let placed = child_eye(&scene.through, shown.origin, eye);
        transform.set_if_neq(placed);
        if turned_on || eye_layers.is_changed() {
            layers.set_if_neq(RenderLayers::clone(eye_layers).without(CHILD_SCENE_LAYER));
        }
        if turned_on || eye_fog.is_changed() {
            *fog = DistanceFog::clone(eye_fog);
        }
        if let Projection::Perspective(lens) = eye_projection {
            let wanted = PerspectiveProjection { near_clip_plane: view_clip_plane(&scene.through, shown.origin, &placed), ..lens.clone() };
            let same = matches!(&*projection, Projection::Perspective(now) if now.fov == wanted.fov
                && now.aspect_ratio == wanted.aspect_ratio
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
        ChildScene { through, zone: 1, far_zone: 2, min: Vec3::ZERO, max: Vec3::ZERO, material: Handle::default() }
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
    fn portal_polygons_fan_into_triangles() {
        let square = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let triangles = fan(&[square, vec![Vec3::Z]]);
        assert_eq!(triangles, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    }
}
