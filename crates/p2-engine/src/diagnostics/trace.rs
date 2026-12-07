use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin, Update};
use bevy::asset::{AssetEvent, Assets};
use bevy::camera::Camera;
use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::core_3d::Transparent3d;
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::prelude::{Has, MessageReader, Query, Res, ResMut, Resource};
use bevy::ecs::system::SystemParam;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Vec3, Vec4Swizzles};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::RenderSystems;
use bevy::transform::components::GlobalTransform;
use bevy_egui::EguiPrimaryContextPass;
use p2_host::trace_sink::{self, NoteKind};
use p2_render::world::components::FollowActor;
use p2_render::world::view::SceneView;
use p2_vm::ObjectId;

use crate::map::{Particles, Session};

mod live;
mod report;
mod viewer;

pub(super) use live::LiveView;
use report::{Source, TraceReport};

pub(super) const TRACE_KEY: KeyCode = KeyCode::F7;
const LONGEST: Duration = Duration::from_secs(30);
const OVERDRAW_NAMED: usize = 5;
const OVERDRAW_COUNTER: &str = "blended overdraw, screens";
const PARENTS: usize = 6;

/// The views' blended items, from the render world's last sort.
#[derive(Resource, Clone, Default)]
struct BlendedViews(Arc<Mutex<Vec<(Entity, Vec<Entity>)>>>);

type Finished = (Arc<TraceReport>, String);

#[derive(Resource, Default)]
pub(super) struct Tracer {
    pub(super) open: bool,
    started: Option<Instant>,
    done: Arc<Mutex<Option<Finished>>>,
    report: Option<Arc<TraceReport>>,
    status: String,
    viewer: viewer::ViewerState,
}

impl Tracer {
    pub(super) fn button_text(&self) -> &'static str {
        if self.started.is_some() { "Stop recording" } else { "Record trace" }
    }

    pub(super) fn toggle(&mut self, map: &str) {
        if self.started.is_some() {
            self.stop(map);
        } else {
            trace_sink::start_recording();
            self.started = Some(Instant::now());
            self.status = "Recording...".into();
        }
    }

    fn stop(&mut self, map: &str) {
        self.started = None;
        let recording = trace_sink::stop_recording();
        self.status = "Writing the trace files...".into();
        let done = self.done.clone();
        let title = format!("{}, map {map}", super::build_name());
        let spawned = std::thread::Builder::new().name("trace writer".into()).spawn(move || {
            let report = Arc::new(TraceReport::build(recording, Source::Recording, title));
            let status = match traces_dir().map(|dir| report.write_files(&dir)) {
                Some(Ok(paths)) => format!("Saved {}", paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(" and ")),
                Some(Err(error)) => format!("Writing the trace failed: {error}"),
                None => "No folder for the trace files".into(),
            };
            *done.lock().unwrap_or_else(PoisonError::into_inner) = Some((report, status));
        });
        if let Err(error) = spawned {
            self.status = format!("Writing the trace failed: {error}");
        }
    }
}

fn traces_dir() -> Option<PathBuf> {
    Some(super::file_path()?.parent()?.join("traces"))
}

pub(super) fn session_map(session: Option<&Session>) -> String {
    session.and_then(Session::map).unwrap_or("none").to_owned()
}

fn follow_tracer(mut tracer: ResMut<Tracer>, session: Option<Res<Session>>, keys: Res<ButtonInput<KeyCode>>) {
    let map = session_map(session.as_deref());
    if keys.just_pressed(TRACE_KEY) {
        tracer.toggle(&map);
    } else if tracer.started.is_some_and(|started| started.elapsed() >= LONGEST) {
        tracer.stop(&map);
    }
    let finished = tracer.done.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some((report, status)) = finished {
        tracer.report = Some(report);
        tracer.status = status;
        tracer.open = true;
        tracer.viewer = viewer::ViewerState::default();
    }
}

#[derive(SystemParam)]
struct Labels<'w, 's> {
    owners: Query<'w, 's, (Option<&'static FollowActor>, Option<&'static ChildOf>)>,
    particles: Option<Res<'w, Particles>>,
}

impl Labels<'_, '_> {
    /// Names an entity by the actor it draws for: its own, an ancestor's, or the particle system it belongs to. The
    /// text names the actor by its index in `actors`, `@0`, `@1`...; the report fills in the names.
    fn label(&self, entity: Entity, actors: &mut Vec<ObjectId>) -> String {
        let mut at = entity;
        for _ in 0..PARENTS {
            let Ok((follow, parent)) = self.owners.get(at) else { break };
            let owner = match (follow, self.particles.as_deref().and_then(|particles| particles.emitter_of(at))) {
                (Some(follow), _) => Some((String::new(), follow.actor)),
                (None, Some((actor, name))) => Some((format!("particles {name} "), actor)),
                (None, None) => None,
            };
            if let Some((text, actor)) = owner {
                actors.push(actor);
                return format!("{text}@{}", actors.len() - 1);
            }
            let Some(parent) = parent else { break };
            at = parent.parent();
        }
        format!("entity {entity}")
    }
}

fn note_empty_meshes(mut events: MessageReader<AssetEvent<Mesh>>, meshes: Res<Assets<Mesh>>, drawn: Query<(Entity, &Mesh3d)>, labels: Labels) {
    for event in events.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = event else { continue };
        if meshes.get(*id).is_none_or(|mesh| mesh.try_attributes().is_err() || mesh.get_vertex_buffer_size() > 0) {
            continue;
        }
        let mut actors = Vec::new();
        let holders: Vec<String> = drawn.iter().filter(|(_, mesh)| mesh.id() == *id).map(|(entity, _)| labels.label(entity, &mut actors)).collect();
        let held = if holders.is_empty() { "no entity draws it yet".to_owned() } else { holders.join(", ") };
        trace_sink::note(NoteKind::EmptyMesh, format!("mesh {id:?}: {held}"), actors, 0.0);
    }
}

fn screen_share(clip_from_world: bevy::math::Mat4, placed: &GlobalTransform, aabb: &Aabb) -> f32 {
    let (center, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
    let (mut low, mut high) = (bevy::math::Vec2::splat(f32::MAX), bevy::math::Vec2::splat(f32::MIN));
    for corner in 0..8 {
        let sign = Vec3::new([-1.0, 1.0][corner & 1], [-1.0, 1.0][(corner >> 1) & 1], [-1.0, 1.0][corner >> 2]);
        let clip = clip_from_world * placed.transform_point(center + half * sign).extend(1.0);
        if clip.w <= 0.0 {
            return 1.0;
        }
        let ndc = clip.xy() / clip.w;
        (low, high) = (low.min(ndc), high.max(ndc));
    }
    let size = (high.min(bevy::math::Vec2::ONE) - low.max(bevy::math::Vec2::NEG_ONE)).max(bevy::math::Vec2::ZERO);
    size.x * size.y / 4.0
}

/// Sums the screen share of each view's blended items: an upper bound on how many times the blended passes cover the
/// screen, since an item's bounds cover more than its pixels.
fn estimate_overdraw(views: Res<BlendedViews>, cameras: Query<(&Camera, &GlobalTransform, Has<SceneView>)>, items: Query<(&GlobalTransform, &Aabb)>, labels: Labels) {
    let views = std::mem::take(&mut *views.0.lock().unwrap_or_else(PoisonError::into_inner));
    for (camera_entity, drawn) in views {
        let Ok((camera, placed, main)) = cameras.get(camera_entity) else { continue };
        let clip_from_world = camera.clip_from_view() * placed.to_matrix().inverse();
        let mut shares: Vec<(f32, Entity)> = drawn.into_iter().filter_map(|item| items.get(item).ok().map(|(placed, aabb)| (screen_share(clip_from_world, placed, aabb), item))).collect();
        let total: f32 = shares.iter().map(|(share, _)| share).sum();
        let view = if main { "main view".to_owned() } else { format!("view {camera_entity}") };
        trace_sink::counter(&format!("{OVERDRAW_COUNTER}: {view}"), f64::from(total));
        shares.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut actors = Vec::new();
        let named: Vec<String> = shares.iter().take(OVERDRAW_NAMED).map(|&(share, item)| format!("{share:.2} {}", labels.label(item, &mut actors))).collect();
        trace_sink::note(NoteKind::Overdraw, format!("{view} {total:.2} screens, {} items: {}", shares.len(), named.join(", ")), actors, f64::from(total));
    }
}

fn collect_blended(views: Res<BlendedViews>, blended: Res<ViewSortedRenderPhases<Transparent3d>>) {
    if !trace_sink::is_collecting() {
        return;
    }
    let list = blended.iter().map(|(view, phase)| (view.main_entity.id(), phase.items.keys().map(|(_, main)| main.id()).collect())).collect();
    *views.0.lock().unwrap_or_else(PoisonError::into_inner) = list;
}

pub(super) struct TracePlugin;

impl Plugin for TracePlugin {
    fn build(&self, app: &mut App) {
        let views = BlendedViews::default();
        app.init_resource::<Tracer>()
            .init_resource::<LiveView>()
            .insert_resource(views.clone())
            .add_systems(Update, (follow_tracer, live::follow_live, (note_empty_meshes, estimate_overdraw).run_if(trace_sink::is_collecting)))
            .add_systems(EguiPrimaryContextPass, (viewer::trace_window, live::live_window));
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.insert_resource(views).add_systems(bevy::render::Render, collect_blended.after(RenderSystems::PhaseSort).before(RenderSystems::Render));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::{AssetApp, AssetPlugin, RenderAssetUsages};
    use bevy::mesh::PrimitiveTopology;

    use super::*;

    #[test]
    fn a_mesh_already_sent_to_the_gpu_is_skipped() {
        let mut app = App::new();
        app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<Mesh>().add_systems(Update, note_empty_meshes);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        assert!(mesh.take_gpu_data().is_ok());
        let _held = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
        app.update();
        app.update();
    }
}
