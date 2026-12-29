use bevy::app::{App, Plugin};
use bevy::core_pipeline::deferred::node::late_deferred_prepass;
use bevy::core_pipeline::prepass::{DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::prelude::Query;
use bevy::ecs::query::{Or, With, Without};
use bevy::ecs::schedule::{IntoScheduleConfigs, ScheduleCleanupPolicy, ScheduleError};
use bevy::pbr::{PreprocessBindGroups, ShadowView, SkipGpuPreprocess, late_prepass_build_indirect_parameters, main_build_indirect_parameters};
use bevy::render::RenderApp;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::view::NoIndirectDrawing;

pub(crate) struct PreprocessReusePlugin;

impl Plugin for PreprocessReusePlugin {
    fn build(&self, _app: &mut App) {}

    // Bevy installs the GPU systems in finish and moves the renderer to its thread in cleanup.
    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        if render.get_schedule(Core3d).is_none() {
            return;
        }
        match render.remove_systems_in_set(Core3d, main_build_indirect_parameters, ScheduleCleanupPolicy::RemoveSystemsOnly) {
            Ok(0) | Err(ScheduleError::SetNotFound) => return,
            Err(error) => {
                bevy::log::warn!("cannot reuse the early indirect draw arguments: {error}");
                return;
            }
            Ok(_) => {}
        }
        render.add_systems(
            Core3d,
            main_build_indirect_parameters
                .run_if(main_build_needed)
                .after(late_prepass_build_indirect_parameters)
                .after(late_deferred_prepass)
                .before(Core3dSystems::MainPass),
        );
    }
}

fn main_build_needed(
    builds: Query<(), (With<PreprocessBindGroups>, Without<SkipGpuPreprocess>, Without<NoIndirectDrawing>)>,
    early_builds: Query<
        (),
        (
            With<PreprocessBindGroups>,
            Without<SkipGpuPreprocess>,
            Without<NoIndirectDrawing>,
            Or<(With<DepthPrepass>, With<NormalPrepass>, With<MotionVectorPrepass>, With<DeferredPrepass>, With<ShadowView>)>,
        ),
    >,
    culled: Query<(), With<OcclusionCulling>>,
) -> bool {
    !builds.is_empty() && (!culled.is_empty() || early_builds.is_empty())
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/preprocess_reuse.rs"]
mod tests;
