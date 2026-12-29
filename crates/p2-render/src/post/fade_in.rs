use std::ops::Range;

use bevy::camera::visibility::VisibilityRange;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::ecs::entity::EntityHashSet;
use bevy::prelude::*;

use crate::world::components::ActorModel;
use p2_host::settings::{ModernLevel, Settings};
use crate::world::frame_facts::FrameFacts;

const SHARE_PER_LEVEL: f32 = 0.025;
const MAX_EYE_OFFSET: f32 = 96.0;
const EYE_OFFSET_STEP: f32 = 16.0;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FadeInSystems;

pub(crate) struct FadeInPlugin;

impl Plugin for FadeInPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(Update, FadeInSystems.after(crate::world::view::SceneViewSystems::Zones).after(crate::modern::ModernGraphicsSystems::Apply))
            .add_systems(Update, (fade_by_cull_distance, normals_for_the_dither).chain().in_set(FadeInSystems));
    }
}

#[derive(Component)]
struct Faded;

/// The game measures cull distance from the view target, Bevy's range from the eye; `eye_offset` is the gap.
fn fade_band(cull_distance: f32, level: u8, eye_offset: f32) -> Option<Range<f32>> {
    let share = f32::from(level.min(10)) * SHARE_PER_LEVEL;
    (cull_distance > 0.0 && level > 0).then(|| {
        let band = (cull_distance * share).max(4.0 * eye_offset);
        (cull_distance - band).max(0.0)..cull_distance + eye_offset
    })
}

fn stepped_eye_offset(offset: f32) -> Option<f32> {
    let stepped = (offset / EYE_OFFSET_STEP).ceil() * EYE_OFFSET_STEP;
    (stepped <= MAX_EYE_OFFSET).then_some(stepped)
}

#[derive(Component)]
struct FadeApplied(Option<Range<f32>>);

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn fade_by_cull_distance(
    mut commands: Commands,
    settings: Res<Settings>,
    facts: Res<FrameFacts>,
    models: Query<(Entity, &ActorModel, Option<&FadeApplied>)>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    joined: Query<Entity, Or<(Changed<ChildOf>, Added<Mesh3d>)>>,
    draws: Query<Option<&VisibilityRange>, With<Mesh3d>>,
    faded: Query<Entity, With<Faded>>,
    applied: Query<Entity, With<FadeApplied>>,
    added: Query<Entity, Added<ActorModel>>,
    mut last: Local<Option<(u8, u32, u32)>>,
) {
    let level = settings.modern_level(ModernLevel::FadeIn);
    let eye_to_view_target = (facts.in_play && level > 0).then(|| facts.eye_to_view_target.unwrap_or(MAX_EYE_OFFSET));
    let Some(eye_offset) = eye_to_view_target.and_then(stepped_eye_offset) else {
        *last = None;
        for entity in &faded {
            commands.entity(entity).remove::<(VisibilityRange, Faded)>();
        }
        for root in &applied {
            commands.entity(root).remove::<FadeApplied>();
        }
        return;
    };
    let joined: EntityHashSet = joined.iter().flat_map(|entity| parents.iter_ancestors(entity)).filter(|&root| models.contains(root)).collect();
    let inputs = (level, eye_offset.to_bits(), facts.cull_version);
    let every_root = last.replace(inputs) != Some(inputs);
    let mut fade = |(root, model, applied): (Entity, &ActorModel, Option<&FadeApplied>)| {
        let cull_distance = facts.cull_distances.get(&model.0).copied().unwrap_or(0.0);
        let band = fade_band(cull_distance, level, eye_offset);
        if applied.is_some_and(|applied| applied.0 == band) && !joined.contains(&root) {
            return;
        }
        commands.entity(root).insert(FadeApplied(band.clone()));
        let wanted = band.map(|end_margin| VisibilityRange { start_margin: 0.0..0.0, end_margin, use_aabb: false });
        for draw in children.iter_descendants(root) {
            let Ok(now) = draws.get(draw) else { continue };
            match &wanted {
                Some(range) if now != Some(range) => {
                    commands.entity(draw).insert((range.clone(), Faded));
                }
                None if faded.contains(draw) => {
                    commands.entity(draw).remove::<(VisibilityRange, Faded)>();
                }
                _ => {}
            }
        }
    };
    if every_root {
        models.iter().for_each(&mut fade);
    } else {
        models.iter_many(joined.iter().copied().chain(&added)).matched().for_each(&mut fade);
    }
}

fn normals_for_the_dither(mut commands: Commands, faded: Query<(), With<Faded>>, cameras: Query<Entity, (With<Camera3d>, With<DepthPrepass>, Without<NormalPrepass>)>) {
    if faded.is_empty() {
        return;
    }
    for camera in &cameras {
        commands.entity(camera).insert(NormalPrepass);
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/fade_in.rs"]
mod tests;
