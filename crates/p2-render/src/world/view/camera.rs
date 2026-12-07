use super::*;
use bevy::math::Mat4;
use bevy::camera::visibility::RenderLayers;
use crate::world::components::{OVERLAY_LAYERS, SUN_VIEW_LAYER};
use crate::hud::overlay_route::{CarriedSlot, HUD_SLOT, HudSlotPlan, overlay_routes};
use bevy::camera::CameraOutputMode;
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
                // After the egui pass: routing reads this frame's 2D layers.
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
        // The HUD takes the widest carried FOV so frustum culling keeps every slot it draws.
        view.set_fov(&mut projection, routed.iter().map(|&other| fov_of(other)).reduce(f32::max).unwrap_or(view_fov));
        if is_hud {
            // The HUD follows the world camera, which turns on a frame after the viewport, so it never loads a stale frame.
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
    mut cameras: Query<
        (Entity, &mut Camera, &mut Transform, &SceneView, &mut Projection, Has<OcclusionCulling>, Has<ScreenSpaceAmbientOcclusion>),
        Without<SkyRoot>,
    >,
    mut sky_roots: Query<&mut Transform, (With<SkyRoot>, Without<SceneView>)>,
    shown: Res<ShownScene>,
) {
    let view_fov = view.view_fov(&facts);
    let viewport = view.bevy_viewport();
    let mut eye = None;
    for (entity, mut camera, mut transform, scene_view, mut projection, culled, ssao) in &mut cameras {
        view.set_fov(&mut projection, view_fov);
        set_camera(&mut camera, viewport.is_some(), viewport.as_ref());
        let fills = view.occlusion_culling
            && viewport.as_ref().is_none_or(|v| {
                let target = camera.physical_target_size();
                v.physical_position == UVec2::ZERO && target.is_some_and(|size| (size.as_ivec2() - v.physical_size.as_ivec2()).abs().max_element() <= 2)
            });
        if fills && !culled {
            commands.entity(entity).insert((DepthPrepass, OcclusionCulling));
        } else if !fills && culled {
            if ssao {
                commands.entity(entity).remove::<OcclusionCulling>();
            } else {
                commands.entity(entity).remove::<(DepthPrepass, OcclusionCulling)>();
            }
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
