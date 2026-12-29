use bevy::app::{App, Plugin, PostUpdate};
use bevy::camera::primitives::{Aabb, Frustum, Sphere};
use bevy::camera::visibility::{
    InheritedVisibility, NoCpuCulling, NoFrustumCulling, RenderLayers, ViewVisibility, VisibilityRange, VisibilitySystems,
};
use bevy::camera::{Camera, Camera3d};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::prelude::{Commands, Entity, Has, Local, Or, Query, Res, ResMut, Resource, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3A;
use bevy::mesh::Mesh3d;
use bevy::render::batching::gpu_preprocessing::GpuPreprocessingSupport;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bevy::transform::components::GlobalTransform;

use crate::world::components::{FollowActor, FollowBone};

pub struct MoverSightPlugin;

impl Plugin for MoverSightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoversSeen>().init_resource::<GpuCulls>().add_systems(
            PostUpdate,
            (
                tag_movers.before(VisibilitySystems::CheckVisibility),
                see_movers.after(VisibilitySystems::CheckVisibility),
            ),
        );
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(ExtractSchedule, learn_gpu_culling);
        }
    }
}

#[derive(Resource, Default)]
pub struct MoversSeen {
    pub drawn: Vec<Entity>,
}

#[derive(Resource, Default, PartialEq)]
struct GpuCulls(bool);

fn learn_gpu_culling(support: Option<Res<GpuPreprocessingSupport>>, mut main_world: ResMut<MainWorld>) {
    let culls = GpuCulls(support.is_some_and(|support| support.is_culling_supported()));
    if let Some(mut known) = main_world.get_resource_mut::<GpuCulls>() {
        known.set_if_neq(culls);
    }
}

fn tag_movers(
    mut commands: Commands,
    culls: Res<GpuCulls>,
    untagged: Query<Entity, (With<Mesh3d>, Or<(With<FollowActor>, With<FollowBone>)>, Without<NoCpuCulling>)>,
) {
    if !culls.0 {
        return;
    }
    for entity in &untagged {
        commands.entity(entity).try_insert(NoCpuCulling);
    }
}

struct Eye {
    frustum: Frustum,
    layers: RenderLayers,
    at: Vec3A,
    no_cpu_culling: bool,
}

struct MoverBounds<'a> {
    inherited: InheritedVisibility,
    layers: &'a RenderLayers,
    aabb: Option<&'a Aabb>,
    transform: &'a GlobalTransform,
    no_frustum_culling: bool,
    range: Option<&'a VisibilityRange>,
}

fn drawn(mover: &MoverBounds, eyes: &[Eye]) -> bool {
    if !mover.inherited.get() {
        return false;
    }
    let world_from_local = mover.transform.affine();
    let origin = match (mover.range.map(|range| range.use_aabb), mover.aabb) {
        (Some(true), Some(aabb)) => world_from_local.transform_point3a(aabb.center),
        _ => mover.transform.translation_vec3a(),
    };
    eyes.iter().any(|eye| {
        eye.layers.intersects(mover.layers)
            && mover.range.is_none_or(|range| range.is_visible_at_all((eye.at - origin).length()))
            && (mover.no_frustum_culling
                || eye.no_cpu_culling
                || mover.aabb.is_none_or(|aabb| {
                    let sphere = Sphere { center: world_from_local.transform_point3a(aabb.center), radius: mover.transform.radius_vec3a(aabb.half_extents) };
                    eye.frustum.intersects_sphere(&sphere, false) && eye.frustum.intersects_obb(aabb, &world_from_local, true, false)
                }))
    })
}

fn see_movers(
    culls: Res<GpuCulls>,
    mut seen: ResMut<MoversSeen>,
    mut movers: Query<
        (Entity, &InheritedVisibility, &mut ViewVisibility, Option<&RenderLayers>, Option<&Aabb>, &GlobalTransform, Has<NoFrustumCulling>, Option<&VisibilityRange>),
        (With<NoCpuCulling>, With<Mesh3d>, Or<(With<FollowActor>, With<FollowBone>)>),
    >,
    cameras: Query<(&Camera, &Frustum, Option<&RenderLayers>, &GlobalTransform, Has<NoCpuCulling>), With<Camera3d>>,
    mut eyes: Local<Vec<Eye>>,
    mut drawn_by: Local<bevy::utils::Parallel<Vec<Entity>>>,
) {
    seen.drawn.clear();
    if !culls.0 {
        return;
    }
    eyes.clear();
    eyes.extend(cameras.iter().filter(|(camera, ..)| camera.is_active).map(|(_, frustum, layers, transform, no_cpu_culling)| Eye {
        frustum: *frustum,
        layers: layers.cloned().unwrap_or_default(),
        at: transform.translation_vec3a(),
        no_cpu_culling,
    }));
    let default_layers = RenderLayers::default();
    let eyes = &*eyes;
    movers.par_iter_mut().for_each(|(entity, inherited, mut view_visibility, layers, aabb, transform, no_frustum_culling, range)| {
        let mover = MoverBounds { inherited: *inherited, layers: layers.unwrap_or(&default_layers), aabb, transform, no_frustum_culling, range };
        let shown = drawn(&mover, eyes);
        view_visibility.set_if_neq(if shown { ViewVisibility::VISIBLE } else { ViewVisibility::HIDDEN });
        if shown {
            drawn_by.scope(|drawn| drawn.push(entity));
        }
    });
    for drawn in drawn_by.iter_mut() {
        seen.drawn.append(drawn);
    }
    seen.drawn.sort_unstable();
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/mover_sight.rs"]
mod tests;
