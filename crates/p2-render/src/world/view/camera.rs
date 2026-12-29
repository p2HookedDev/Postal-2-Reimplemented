use super::*;
use bevy::math::Mat4;
use bevy::camera::visibility::RenderLayers;
use crate::world::components::{OVERLAY_LAYERS, SUN_VIEW_LAYER};
use crate::hud::overlay_route::{CarriedSlot, HUD_SLOT, HudSlotPlan, overlay_routes};
use bevy::camera::{CameraOutputMode, Hdr, RenderTarget};
use crate::post::resolution::{ScaledScene, WorldResolution};
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::ecs::message::MessageReader;
use crate::world::scene::SkyPlace;

pub fn view_rotation(rotation: Rotator) -> Quat {
    let matrix = rotator_matrix(rotation);
    let axis = |i: usize| {
        let v = matrix.col(i);
        Vec3::new(v.x, v.z, v.y)
    };
    let (forward, right, up) = (axis(0), axis(1), axis(2));
    Quat::from_mat3(&Mat3::from_cols(right, up, -forward)).normalize()
}


const DEFAULT_MIP_BIAS: f32 = -0.5;

pub(super) fn plain_output() -> (Msaa, Tonemapping, DebandDither, MipBias) {
    (Msaa::Off, Tonemapping::None, DebandDither::Disabled, MipBias(DEFAULT_MIP_BIAS))
}

#[derive(SystemParam)]
pub(super) struct SceneCameras<'w, 's> {
    pub(super) views: Query<'w, 's, &'static mut SceneView>,
}

fn set_camera(camera: &mut Mut<Camera>, is_active: bool, viewport: Option<&Viewport>) {
    if camera.is_active != is_active {
        camera.is_active = is_active;
    }
    let same = match (camera.viewport.as_ref(), viewport) {
        (None, None) => true,
        (Some(a), Some(b)) => a.physical_position == b.physical_position && a.physical_size == b.physical_size && a.depth == b.depth,
        _ => false,
    };
    if !same {
        camera.viewport = viewport.cloned();
    }
}

pub(super) struct ViewCameraPlugin;

impl Plugin for ViewCameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HudSlotPlan>()
            .add_plugins(ExtractResourcePlugin::<HudSlotPlan>::default())
            .add_message::<SkyPlace>()
            .add_systems(Update, place_camera.in_set(SceneViewSystems::Place))
            .add_systems(Update, move_sky.before(place_camera))
            .add_systems(PostUpdate, show_canvas_layers.after(EguiPostUpdateSet::EndPass))
            .add_systems(
                PostUpdate,
                place_overlay_cameras.in_set(SceneViewSystems::Overlays).after(EguiPostUpdateSet::EndPass).before(CameraUpdateSystems).before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

pub(super) fn hud_may_carry(viewport: Option<&Viewport>, hud_size: Option<UVec2>) -> bool {
    viewport.is_some_and(|v| v.physical_position == UVec2::ZERO && Some(v.physical_size) == hud_size)
}

fn set_hud_output(camera: &mut Mut<Camera>, loads: bool) {
    if matches!(camera.clear_color, ClearColorConfig::None) == loads {
        return;
    }
    let (clear_color, output_mode) = if loads { (ClearColorConfig::None, CameraOutputMode::default()) } else { hud_alone() };
    camera.clear_color = clear_color;
    camera.output_mode = output_mode;
}

fn place_overlay_cameras(
    view: Res<MainView>,
    hud: Res<HudView>,
    facts: Res<FrameFacts>,
    look: Res<crate::world::components::OverlayLook>,
    mut plan: ResMut<HudSlotPlan>,
    cameras: Query<(&Transform, &Camera), (With<SceneView>, Without<OverlayCamera>)>,
    mut overlays: Query<(&mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &OverlayCamera, Has<HudCamera>), Without<SceneView>>,
) {
    let viewport = view.bevy_viewport();
    let view_fov = view.view_fov(&facts);
    let view_transform = look.0.or_else(|| cameras.iter().next().map(|(transform, _)| *transform));
    let world_drawn = cameras.iter().any(|(_, camera)| camera.is_active);
    let fov_of = |slot: usize| hud.overlays.get(slot).map(|start| start.fov).filter(|&fov| fov > 0.0).unwrap_or(view_fov);
    let shown = hud.overlays.len().min(OVERLAY_LAYERS.len());
    let hud_size = overlays.iter().find(|&(.., is_hud)| is_hud).and_then(|(camera, ..)| camera.physical_target_size());
    let routes = overlay_routes(shown, view.canvas_below, hud_may_carry(viewport.as_ref(), hud_size));
    let carried = hud.overlays.iter().enumerate().take(shown).filter(|&(slot, _)| routes[slot] == HUD_SLOT);
    plan.set_if_neq(HudSlotPlan { carried: carried.map(|(slot, start)| CarriedSlot { slot, fov: view.vertical_fov(fov_of(slot)), clear_z: start.clear_z }).collect() });
    for (mut camera, mut transform, mut projection, mut layers, OverlayCamera(slot), is_hud) in &mut overlays {
        let routed: Vec<usize> = (0..shown).filter(|&other| routes[other] == *slot).collect();
        view.set_fov(&mut projection, routed.iter().map(|&other| fov_of(other)).reduce(f32::max).unwrap_or(view_fov));
        if is_hud {
            set_hud_output(&mut camera, world_drawn);
        } else {
            set_camera(&mut camera, viewport.is_some() && !routed.is_empty(), viewport.as_ref());
        }
        let own = OVERLAY_LAYERS.get(*slot).map_or_else(RenderLayers::none, |&layer| RenderLayers::layer(layer));
        let mut seen = routed.iter().filter_map(|&other| OVERLAY_LAYERS.get(other)).fold(own, |seen, &layer| seen.with(layer));
        if layers.intersects(&RenderLayers::layer(SUN_VIEW_LAYER)) {
            seen = seen.with(SUN_VIEW_LAYER);
        }
        layers.set_if_neq(seen);
        if let Some(placed) = view_transform
            && *transform != placed
        {
            *transform = placed;
        }
    }
}

fn move_sky(mut places: MessageReader<SkyPlace>, mut shown: ResMut<ShownScene>) {
    let Some(place) = places.read().last() else { return };
    let wanted = Some((place.position + shown.origin, place.rotation));
    if shown.sky_zone == Some(place.zone) && shown.sky_place != wanted {
        shown.sky_place = wanted;
    }
}

fn show_canvas_layers(view: Res<MainView>, mut layers: Query<(&mut Camera, &CanvasLayer)>) {
    for (mut camera, CanvasLayer(slot)) in &mut layers {
        let shown = view.canvas_below.get(*slot).copied().unwrap_or(false);
        if camera.is_active != shown {
            camera.is_active = shown;
        }
    }
}

fn place_camera(
    mut commands: Commands,
    view: Res<MainView>,
    facts: Res<FrameFacts>,
    resolution: WorldResolution,
    mut cameras: Query<
        (Entity, &mut Camera, &mut Transform, &SceneView, &mut Projection, Has<OcclusionCulling>, &mut RenderTarget, Has<Hdr>, &Msaa, Option<&ScaledScene>),
        Without<SkyRoot>,
    >,
    mut sky_roots: Query<&mut Transform, (With<SkyRoot>, Without<SceneView>)>,
    shown: Res<ShownScene>,
) {
    let view_fov = view.view_fov(&facts);
    let viewport = view.bevy_viewport();
    let mut eye = None;
    for (entity, mut camera, mut transform, scene_view, mut projection, culled, mut target, hdr, msaa, previous) in &mut cameras {
        view.set_fov(&mut projection, view_fov);
        let scaled = if hdr && *msaa == Msaa::Off { resolution.choose(viewport.as_ref(), &camera, &target, previous) } else { None };
        if scaled.as_ref() != previous {
            if let Some(scene) = scaled {
                *target = RenderTarget::None { size: scene.size };
                commands.entity(entity).insert(scene);
                bevy::log::info!("world render size {}x{} with native overlays", scene.size.x, scene.size.y);
            } else {
                if matches!(*target, RenderTarget::None { size } if previous.is_some_and(|s| s.size == size)) {
                    *target = RenderTarget::default();
                }
                commands.entity(entity).remove::<ScaledScene>();
            }
            projection.set_changed();
        }
        let area = viewport.as_ref().filter(|_| scaled.is_none());
        set_camera(&mut camera, viewport.is_some(), area);
        let fills = view.occlusion_culling
            && area.is_none_or(|v| {
                let target = camera.physical_target_size();
                v.physical_position == UVec2::ZERO && target.is_some_and(|size| (size.as_ivec2() - v.physical_size.as_ivec2()).abs().max_element() <= 2)
            });
        if fills && !culled {
            commands.entity(entity).insert((DepthPrepass, OcclusionCulling));
        } else if !fills && culled {
            commands.entity(entity).remove::<OcclusionCulling>();
        }
        eye = Some(scene_view.position);
        let placed = Transform::from_translation(scene_view.position).with_rotation(scene_view.rotation);
        if *transform != placed {
            *transform = placed;
        }
    }
    if let (Some(eye), Some((sky_eye, turn))) = (eye, shown.sky_place) {
        let placed = Transform::from_matrix(Mat4::from_translation(eye) * Mat4::from_quat(turn.inverse()) * Mat4::from_translation(shown.origin - sky_eye));
        for mut transform in &mut sky_roots {
            transform.set_if_neq(placed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::World;

    #[test]
    fn world_scaling_restores_the_primary_camera_and_leaves_other_targets_alone() {
        use crate::post::resolution::test_device_limit;
        use p2_host::settings::{MODERN_GRAPHICS, MODERN_RENDER_SCALE};
        let settings = |master: &str, scale: &str| Settings::read(|query| match query {
            MODERN_GRAPHICS => master,
            MODERN_RENDER_SCALE => scale,
            _ => "",
        }.to_owned());
        let mut app = App::new();
        let native = UVec2::new(1280, 720);
        let offset = UVec2::new(140, 0);
        app.insert_resource(MainView { viewport: Some((offset, native)), ..Default::default() })
            .init_resource::<FrameFacts>()
            .init_resource::<ShownScene>()
            .insert_resource(settings("True", "0"))
            .add_systems(Update, place_camera);
        let scene = app.world_mut().spawn((
            Camera3d::default(), SceneView::default(), Hdr, Msaa::Off,
            Camera { output_mode: CameraOutputMode::Skip, clear_color: ClearColorConfig::Custom(Color::WHITE), ..Default::default() },
        )).id();
        let hud = app.world_mut().spawn((hud_camera(), Hdr)).id();
        let scaled = |app: &App| app.world().get::<ScaledScene>(scene).map(|scene| scene.size);
        test_device_limit(&mut app, 0);
        app.update();
        assert_eq!(scaled(&app), None);
        test_device_limit(&mut app, 8192);
        app.update();
        assert_eq!(scaled(&app), Some(native / 2));
        let camera = app.world().get::<Camera>(scene).unwrap();
        assert!(camera.viewport.is_none() && matches!(camera.clear_color, ClearColorConfig::Custom(Color::WHITE)));
        assert!(matches!(app.world().get::<RenderTarget>(hud), Some(RenderTarget::Window(_))));
        app.insert_resource(settings("True", "7"));
        app.update();
        assert_eq!(scaled(&app), Some(native * 2));
        app.world_mut().get_mut::<Camera>(hud).unwrap().is_active = false;
        app.update();
        assert_eq!(scaled(&app), None);
        app.world_mut().get_mut::<Camera>(hud).unwrap().is_active = true;
        app.update();
        assert_eq!(scaled(&app), Some(native * 2));
        app.insert_resource(settings("False", "7"));
        app.update();
        assert_eq!(scaled(&app), None);
        let viewport = app.world().get::<Camera>(scene).unwrap().viewport.as_ref().unwrap();
        assert_eq!((viewport.physical_position, viewport.physical_size), (offset, native));
        assert!(matches!(app.world().get::<RenderTarget>(scene), Some(RenderTarget::Window(_))));
        app.insert_resource(settings("True", "5"));
        app.update();
        let other = UVec2::splat(64);
        app.world_mut().entity_mut(scene).insert(RenderTarget::None { size: other });
        app.update();
        assert_eq!(scaled(&app), None);
        assert!(matches!(app.world().get::<RenderTarget>(scene), Some(RenderTarget::None { size }) if *size == other));
    }

    #[test]
    fn the_hud_carries_only_where_the_overlay_would_draw_the_same_pixels() {
        let size = UVec2::new(1920, 1080);
        let full = Viewport { physical_size: size, ..Default::default() };
        assert!(hud_may_carry(Some(&full), Some(size)));
        assert!(!hud_may_carry(Some(&full), Some(UVec2::new(2560, 1080))));
        assert!(!hud_may_carry(Some(&Viewport { physical_position: UVec2::new(200, 0), ..full }), Some(size)));
        assert!(!hud_may_carry(None, Some(size)));
    }

    #[test]
    fn the_hud_draws_on_the_frame_only_while_it_loads() {
        let mut world = World::new();
        let (clear_color, output_mode) = hud_alone();
        let hud = world.spawn(Camera { clear_color, output_mode, ..Default::default() }).id();
        for loads in [true, false] {
            if let Some(mut camera) = world.get_mut::<Camera>(hud) {
                set_hud_output(&mut camera, loads);
            }
            let camera = world.get::<Camera>(hud).expect("spawned");
            assert_eq!(matches!(camera.clear_color, ClearColorConfig::None), loads);
            assert_eq!(matches!(camera.output_mode, CameraOutputMode::Write { blend_state: None, .. }), loads);
        }
    }
}
