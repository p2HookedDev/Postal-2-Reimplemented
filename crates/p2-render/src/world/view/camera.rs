use super::*;
use bevy::math::Mat4;
use bevy::camera::visibility::RenderLayers;
use crate::world::components::{HUD_PROXY_LAYER, OVERLAY_LIGHT_LAYER, SUN_VIEW_LAYER};
use crate::hud::overlay_route::{CarriedSlot, HudSlotPlan, first_carried_slot};
use bevy_egui::{EguiOutput, EguiRenderOutput};
use bevy::camera::{Camera3dDepthLoadOp, CameraOutputMode, Hdr, RenderTarget};
use crate::post::resolution::{ScaledScene, WorldResolution};
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_resource::{BlendComponent, BlendFactor, BlendOperation, BlendState};
use bevy::ecs::message::MessageReader;
use crate::world::scene::SkyPlace;
use p2_host::settings::SHIPPED_TEX_MIP_BIAS;

pub fn view_rotation(rotation: Rotator) -> Quat {
    let matrix = rotator_matrix(rotation);
    let axis = |i: usize| {
        let v = matrix.col(i);
        Vec3::new(v.x, v.z, v.y)
    };
    let (forward, right, up) = (axis(0), axis(1), axis(2));
    Quat::from_mat3(&Mat3::from_cols(right, up, -forward)).normalize()
}

#[derive(Component)]
pub(super) struct FollowsMipBias;

pub(super) fn plain_output() -> (Msaa, Tonemapping, DebandDither, MipBias, FollowsMipBias) {
    (Msaa::Off, Tonemapping::None, DebandDither::Disabled, MipBias(SHIPPED_TEX_MIP_BIAS), FollowsMipBias)
}

fn follow_mip_bias(settings: Option<Res<Settings>>, mut cameras: Query<&mut MipBias, With<FollowsMipBias>>, added: Query<(), Added<FollowsMipBias>>) {
    let Some(settings) = settings.filter(|settings| settings.is_changed() || !added.is_empty()) else { return };
    let wanted = settings.texture_mip_bias();
    for mut bias in &mut cameras {
        if bias.0 != wanted {
            bias.0 = wanted;
        }
    }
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
            .add_systems(PostUpdate, reset_canvas.before(EguiPostUpdateSet::EndPass).before(SceneViewSystems::Overlays))
            .add_systems(PostUpdate, follow_mip_bias.after(SceneViewSystems::Overlays))
            .add_systems(
                PostUpdate,
                (prepare_overlay_cameras, (place_overlay_cameras, show_canvas_layers))
                    .chain()
                    .in_set(SceneViewSystems::Overlays)
                    .after(EguiPostUpdateSet::EndPass)
                    .before(EguiPostUpdateSet::PostProcessOutput)
                    .before(CameraUpdateSystems)
                    .before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

pub(super) fn hud_may_carry(viewport: Option<&Viewport>, hud_size: Option<UVec2>) -> bool {
    viewport.is_some_and(|v| v.physical_position == UVec2::ZERO && Some(v.physical_size) == hud_size)
}

/// Solid sky marks the frame with alpha 0, so that alpha must neither blend the colour nor reach the window.
const REPLACE_KEEP_ALPHA: BlendState = BlendState {
    color: BlendComponent::REPLACE,
    alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
};

fn set_hud_output(camera: &mut Mut<Camera>, loads: bool) {
    if matches!(camera.clear_color, ClearColorConfig::None) == loads {
        return;
    }
    let (clear_color, output_mode) = if loads {
        (ClearColorConfig::None, CameraOutputMode::Write { blend_state: Some(REPLACE_KEEP_ALPHA), clear_color: ClearColorConfig::Custom(Color::BLACK) })
    } else {
        hud_alone()
    };
    camera.clear_color = clear_color;
    camera.output_mode = output_mode;
}

fn reset_canvas(mut view: ResMut<MainView>) {
    view.canvas_below.clear();
}

#[derive(SystemParam)]
struct OverlayPool<'w, 's> {
    hud: Query<'w, 's, &'static Camera, With<HudCamera>>,
    actors: Query<'w, 's, (), (With<OverlayCamera>, Without<HudCamera>)>,
    layers: Query<'w, 's, (), With<CanvasLayer>>,
    scene: Query<'w, 's, (&'static RenderTarget, &'static Msaa, Has<Hdr>, &'static AmbientLight, &'static RenderLayers, Has<ScaledScene>), With<SceneView>>,
}

fn prepare_overlay_cameras(
    mut commands: Commands,
    view: Res<MainView>,
    hud: Res<HudView>,
    facts: Res<FrameFacts>,
    mut plan: ResMut<HudSlotPlan>,
    pool: OverlayPool,
) {
    let viewport = view.bevy_viewport();
    let hud_size = pool.hud.single().ok().filter(|camera| camera.is_active).and_then(Camera::physical_target_size);
    let first = first_carried_slot(hud.overlays.len(), &view.canvas_below, hud_may_carry(viewport.as_ref(), hud_size));
    let carried = hud.overlays.iter().enumerate().skip(first).map(|(slot, start)| {
        let degrees = if start.fov > 0.0 { start.fov } else { view.view_fov(&facts) };
        CarriedSlot { slot, fov: view.vertical_fov(degrees), clear_z: start.clear_z }
    });
    plan.set_if_neq(HudSlotPlan { carried: carried.collect() });

    let Ok((target, msaa, hdr, ambient, layers, scaled)) = pool.scene.single() else { return };
    let spawn = |commands: &mut Commands, order, layers: RenderLayers| {
        let camera = Camera { order, clear_color: ClearColorConfig::None, ..Default::default() };
        let target = if scaled { RenderTarget::default() } else { target.clone() };
        // A 2D segment must leave the preceding actor's depth intact.
        let depth = Camera3d { depth_load_op: Camera3dDepthLoadOp::Load, ..Default::default() };
        let mut entity = commands.spawn((depth, plain_output(), camera, target, layers));
        entity.insert(*msaa);
        if hdr {
            entity.insert(Hdr);
        }
        entity.id()
    };
    for index in pool.layers.iter().len()..view.canvas_below.len() {
        let entity = spawn(&mut commands, 0, RenderLayers::none());
        commands.entity(entity).insert((CanvasLayer(index), ClusterConfig::None, EguiOutput::default(), EguiRenderOutput::default()));
    }
    if viewport.is_none() {
        return;
    }
    let sun = layers.intersection(&RenderLayers::layer(SUN_VIEW_LAYER));
    for slot in pool.actors.iter().len()..first {
        let entity = spawn(&mut commands, 2 * slot as isize + 2, sun.clone());
        commands.entity(entity).insert((
            Projection::Perspective(PerspectiveProjection { near: NEAR_CLIPPING_PLANE, far: 10_000.0, ..Default::default() }),
            ClusterConfig::Single,
            OverlayCamera::Slot(slot),
            ShadowFilteringMethod::default(),
            ambient.clone(),
        ));
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn place_overlay_cameras(
    view: Res<MainView>,
    hold: Option<Res<crate::gpu::compiling::LoadHold>>,
    hud: Res<HudView>,
    facts: Res<FrameFacts>,
    look: Res<crate::world::components::OverlayLook>,
    plan: Res<HudSlotPlan>,
    cameras: Query<(&Transform, &Camera, &RenderTarget, &Msaa), (With<SceneView>, Without<OverlayCamera>)>,
    mut overlays: Query<(&mut Camera, &mut Transform, &mut Projection, &mut RenderLayers, &OverlayCamera, &mut Camera3d, &RenderTarget, &Msaa), Without<SceneView>>,
) {
    let viewport = view.bevy_viewport();
    let view_fov = view.view_fov(&facts);
    let view_transform = look.0.or_else(|| cameras.iter().next().map(|(transform, ..)| *transform));
    let world_depth = cameras.iter().find(|(_, camera, ..)| camera.is_active).map(|(_, _, target, msaa)| (target.normalize(None), *msaa));
    let fov_of = |slot: usize| hud.overlays.get(slot).map(|start| start.fov).filter(|&fov| fov > 0.0).unwrap_or(view_fov);
    let first = hud.overlays.len() - plan.carried.len();
    for (mut camera, mut transform, mut projection, mut layers, &role, mut depth, target, msaa) in &mut overlays {
        let slots = match role {
            OverlayCamera::Hud => {
                set_hud_output(&mut camera, world_depth.is_some());
                first..hud.overlays.len()
            }
            OverlayCamera::Slot(slot) => {
                let active = viewport.is_some() && slot < first;
                set_camera(&mut camera, active, viewport.as_ref());
                if !active {
                    continue;
                }
                slot..slot + 1
            }
        };
        // Bevy shares depth between 3D views with the same target and sample count.
        let clear = hud.overlays.get(slots.start).is_some_and(|start| {
            start.clear_z || (slots.start == 0 && world_depth != Some((target.normalize(None), *msaa)))
        });
        if matches!(depth.depth_load_op, Camera3dDepthLoadOp::Clear(_)) != clear {
            depth.depth_load_op = if clear { Camera3dDepthLoadOp::Clear(0.0) } else { Camera3dDepthLoadOp::Load };
        }
        view.set_fov(&mut projection, slots.clone().map(fov_of).reduce(f32::max).unwrap_or(view_fov));
        let lights = if slots.is_empty() { RenderLayers::none() } else { RenderLayers::layer(OVERLAY_LIGHT_LAYER) };
        let mut seen = slots.fold(lights, |seen, slot| seen.with(FIRST_OVERLAY_LAYER + slot));
        if role == OverlayCamera::Hud && hold.as_deref().is_some_and(|hold| hold.0) {
            seen = seen.with(HUD_PROXY_LAYER);
        }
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

fn show_canvas_layers(view: Res<MainView>, mut layers: Query<(&mut Camera, &CanvasLayer, &mut EguiOutput, &mut EguiRenderOutput)>) {
    for (mut camera, &CanvasLayer(index), mut output, mut render) in &mut layers {
        let slot = view.canvas_below.get(index);
        set_camera(&mut camera, slot.is_some(), None);
        let Some(&slot) = slot else { continue };
        let order = 2 * slot as isize + 1;
        if camera.order != order {
            camera.order = order;
        }
        let ctx = &view.canvas_layers[index];
        let frame = ctx.end_pass();
        output.pixels_per_point = frame.pixels_per_point;
        render.paint_jobs = ctx.tessellate(frame.shapes, frame.pixels_per_point);
        render.textures_delta = frame.textures_delta;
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
#[path = "../../../../p2-tests/unit/p2-render/world/view/camera.rs"]
mod tests;
