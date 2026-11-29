use super::*;
use bevy::asset::{Asset, RenderAssetUsages};
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::ecs::change_detection::Ref;
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureFormat};
use bevy::shader::{Shader, ShaderRef};
use p2_render_cpu::Plane;
use p2_vm::{warp_clip_plane, warp_view};

use crate::gpu::shaders::{add_shaders, shader_handle};
use crate::world::components::WARP_LAYER;
use super::zone_culling::walk_view;

const WARP_SHADER: Handle<Shader> = shader_handle("warp_portal.wesl");

pub struct WarpView {
    pub this_side: [Vector; 4],
    pub other_side: [Vector; 4],
    pub zone: u8,
    pub other_zone: u8,
    pub polygons: Vec<Vec<Vec3>>,
}

#[derive(Component)]
pub struct WarpPortal {
    pub this_side: [Vector; 4],
    pub other_side: [Vector; 4],
    pub zone: u8,
    pub other_zone: u8,
    pub min: Vec3,
    pub max: Vec3,
    pub camera: Entity,
    pub material: Handle<WarpMaterial>,
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct WarpCamera(pub Handle<Image>);

pub(super) const MAX_LIVE_PORTALS: usize = 3;

#[derive(Resource, Default)]
pub(super) struct WarpSight(pub(super) Vec<Entity>);

#[derive(Resource)]
pub(super) struct PendingWarps(pub(super) Vec<WarpView>);

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct WarpMaterial {
    #[texture(0)]
    #[sampler(1)]
    far_side: Handle<Image>,
}

impl Material for WarpMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(WARP_SHADER)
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
        Ok(())
    }
}

pub(super) struct WarpPortalPlugin;

impl Plugin for WarpPortalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WarpSight>()
            .add_systems(Update, spawn_warp_portals.after(MainViewSystems::Apply).before(SceneViewSystems::Zones))
            .add_systems(Update, aim_warp_cameras.after(SceneViewSystems::Zones).in_set(MainViewSystems::Camera));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, ["warp_portal.wesl"]);
        app.add_plugins((MaterialPlugin::<WarpMaterial>::default(), ExtractComponentPlugin::<WarpCamera>::default()));
    }
}

fn warp_camera(image: Handle<Image>) -> impl Bundle {
    (
        Camera3d::default(),
        plain_output(),
        Camera { is_active: false, order: -2, ..Default::default() },
        RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor: 1.0 }),
        Projection::Perspective(PerspectiveProjection { near: NEAR_CLIPPING_PLANE, far: 500_000.0, ..Default::default() }),
        Transform::default(),
        RenderLayers::layer(0),
        crate::world::world_pass::WorldCamera,
        ClusterConfig::FixedZ {
            total: 1536,
            z_slices: 16,
            z_config: ClusterZConfig { first_slice_depth: 100.0, ..Default::default() },
            dynamic_resizing: true,
        },
        DistanceFog { color: Color::NONE, ..Default::default() },
        AmbientLight { affects_lightmapped_meshes: false, ..Default::default() },
        WarpCamera(image),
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

fn spawn_warp_portals(
    mut commands: Commands,
    pending: Option<ResMut<PendingWarps>>,
    shown: Res<ShownScene>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Option<ResMut<Assets<WarpMaterial>>>,
) {
    let (Some(mut pending), Some(mut materials)) = (pending.filter(|pending| !pending.0.is_empty()), materials) else { return };
    for warp in std::mem::take(&mut pending.0) {
        let Some((min, max)) = warp.polygons.iter().flatten().map(|&point| point + shown.origin).fold(None, |bounds: Option<(Vec3, Vec3)>, point| {
            Some(bounds.map_or((point, point), |(min, max)| (min.min(point), max.max(point))))
        }) else {
            continue;
        };
        let image = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
        let camera = commands.spawn(warp_camera(image.clone())).id();
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, fan(&warp.polygons))
            .with_computed_flat_normals();
        let material = materials.add(WarpMaterial { far_side: image });
        commands.spawn((
            MapModel,
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(shown.origin),
            Visibility::default(),
            RenderLayers::layer(WARP_LAYER),
            WarpPortal { this_side: warp.this_side, other_side: warp.other_side, zone: warp.zone, other_zone: warp.other_zone, min, max, camera, material },
        ));
    }
}

fn to_unreal(point: Vec3, origin: Vec3) -> Vector {
    Vector::from(to_bevy(point - origin))
}

pub(super) fn warped_eye(this_side: [Vector; 4], other_side: [Vector; 4], origin: Vec3, eye: &Transform) -> Transform {
    let place = |point: Vector| warp_view(this_side, other_side, point, Rotator::default()).0;
    let base = place(Vector::ZERO);
    let turn = |direction: Vec3| Vec3::from(to_bevy(place(Vector::from(to_bevy(direction))) - base));
    let position = Vec3::from(to_bevy(place(to_unreal(eye.translation, origin)))) + origin;
    Transform::from_translation(position).looking_to(turn(*eye.forward()), turn(*eye.up()))
}

/// The portal's plane in the warped camera's view space, normal away from the eye, as Bevy's near clip plane wants.
pub(super) fn view_clip_plane(other_side: [Vector; 4], origin: Vec3, eye: &Transform) -> Vec4 {
    let (normal, _) = warp_clip_plane(other_side, to_unreal(eye.translation, origin));
    let view = eye.compute_affine().inverse();
    let normal = view.transform_vector3(Vec3::from(to_bevy(normal))).normalize_or_zero();
    let point = view.transform_point3(Vec3::from(to_bevy(other_side[0])) + origin);
    normal.extend(-normal.dot(point))
}

pub(super) fn far_walk_view(portal: &WarpPortal, eye: &Transform, projection: &Projection, origin: Vec3) -> (Vector, Vec<Plane>) {
    let warped = warped_eye(portal.this_side, portal.other_side, origin, eye);
    let at = to_unreal(warped.translation, origin);
    let (normal, d) = warp_clip_plane(portal.other_side, at);
    let mut planes = walk_view(&warped, projection, origin);
    planes.push(Plane { normal, d });
    (at, planes)
}

fn aim_warp_cameras(
    view: Res<MainView>,
    shown: Res<ShownScene>,
    sight: Res<WarpSight>,
    portals: Query<(Entity, &WarpPortal)>,
    eyes: Query<(&Transform, &Projection, Ref<RenderLayers>, Ref<DistanceFog>), (With<SceneView>, Without<WarpCamera>)>,
    mut cameras: Query<(&mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &mut DistanceFog, &WarpCamera), Without<SceneView>>,
    (mut images, mut materials): (ResMut<Assets<Image>>, Option<ResMut<Assets<WarpMaterial>>>),
) {
    if portals.is_empty() {
        return;
    }
    let eye = eyes.iter().next();
    let size = view.bevy_viewport().map(|viewport| viewport.physical_size).filter(|size| size.min_element() > 0);
    for (entity, portal) in &portals {
        let Ok((mut camera, mut transform, mut projection, mut layers, mut fog, WarpCamera(image))) = cameras.get_mut(portal.camera) else { continue };
        let aim = eye.as_ref().zip(size).filter(|_| sight.0.contains(&entity));
        let turned_on = !camera.is_active && aim.is_some();
        if camera.is_active != aim.is_some() {
            camera.is_active = aim.is_some();
        }
        let Some((seen_from, size)) = aim else { continue };
        let (eye, eye_projection, eye_layers, eye_fog) = seen_from;
        let placed = warped_eye(portal.this_side, portal.other_side, shown.origin, eye);
        transform.set_if_neq(placed);
        if turned_on || eye_layers.is_changed() {
            layers.set_if_neq(RenderLayers::clone(eye_layers).without(WARP_LAYER));
        }
        if turned_on || eye_fog.is_changed() {
            *fog = DistanceFog::clone(eye_fog);
        }
        if let Projection::Perspective(lens) = eye_projection {
            let wanted = PerspectiveProjection { near_clip_plane: view_clip_plane(portal.other_side, shown.origin, &placed), ..lens.clone() };
            let same = matches!(&*projection, Projection::Perspective(now) if now.fov == wanted.fov
                && now.aspect_ratio == wanted.aspect_ratio
                && now.near == wanted.near
                && now.far == wanted.far
                && now.near_clip_plane == wanted.near_clip_plane);
            if !same {
                *projection = Projection::Perspective(wanted);
            }
        }
        if images.get(image).is_some_and(|target| target.size() != size)
            && let Some(mut target) = images.get_mut(image)
        {
            target.resize(Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 });
            if let Some(mut material) = materials.as_mut().and_then(|materials| materials.get_mut(&portal.material)) {
                material.far_side = image.clone();
            }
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
        let plane = view_clip_plane(side, Vec3::ZERO, &Transform::default());
        assert!((plane - Vec4::new(0.0, 0.0, -1.0, -10.0)).length() < 1e-4, "{plane}");
    }

    #[test]
    fn the_view_plane_keeps_only_what_lies_beyond_the_portal() {
        let side = frame([40.0, 30.0, 20.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let origin = Vec3::new(5.0, -6.0, 7.0);
        let at = |point: [f32; 3]| Vec3::from(to_bevy(point)) + origin;
        for (eye, before, beyond) in [([0.0, 25.0, 30.0], [30.0, 30.0, 20.0], [60.0, 10.0, 20.0]), ([90.0, 20.0, 10.0], [50.0, 30.0, 25.0], [10.0, 35.0, 20.0])] {
            let eye = Transform::from_translation(at(eye)).looking_at(at([40.0, 30.0, 20.0]), Vec3::Y);
            let plane = view_clip_plane(side, origin, &eye);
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
        let portal = WarpPortal { this_side: here, other_side: there, zone: 1, other_zone: 2, min: Vec3::ZERO, max: Vec3::ZERO, camera: Entity::PLACEHOLDER, material: Handle::default() };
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
    fn portal_polygons_fan_into_triangles() {
        let square = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let triangles = fan(&[square, vec![Vec3::Z]]);
        assert_eq!(triangles, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    }
}
