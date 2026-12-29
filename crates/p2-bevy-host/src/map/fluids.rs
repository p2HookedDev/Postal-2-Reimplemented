use super::*;
use p2_math::Vector;
use p2_particles::{FluidSurface, View};
use p2_render::effects::fluids::FluidDrawn;
use p2_render::world::scene::MaterialImages;

pub(super) fn camera_view(camera: &Transform, origin: Vec3) -> View {
    let unreal = |v: Vec3| Vector::from(to_bevy(v.to_array()));
    View { location: unreal(camera.translation - origin), right: unreal(camera.rotation * Vec3::X), up: unreal(camera.rotation * Vec3::Y) }
}

pub(super) struct FluidShown {
    object: ObjectId,
    surface: FluidSurface,
    entity: Entity,
    bounds: (Vector, Vector),
    shown: bool,
    since_drawn: f32,
    seconds: f32,
}

#[derive(Resource, Default)]
pub struct Fluids(Vec<FluidShown>);

pub(super) fn with_images(fluids: Vec<FluidActor>, game: &mut Game, t: &mut PendingAssets, materials: &MaterialCache) -> Vec<(FluidActor, MaterialImages)> {
    let with_skin = |fluid: FluidActor| {
        let (package, export) = game.export_by_path(fluid.skin.as_deref()?)?;
        let Some(images) = materials.images(game, t, package, export_reference(export)) else {
            bevy::log::warn!("fluid surface not drawn, no material from skin {:?}", fluid.skin);
            return None;
        };
        Some((fluid, images))
    };
    fluids.into_iter().filter_map(with_skin).collect()
}

pub(super) fn add_fluids(fluids: Vec<(FluidActor, MaterialImages)>, origin: Vec3, t: &mut SceneTargets) {
    for (mut fluid, images) in fluids {
        let shown = if fluid.hidden { Visibility::Hidden } else { Visibility::Inherited };
        let parent = spawn_actor_root(&mut t.commands, fluid.object, origin);
        let drawn = FluidDrawn { images, vertices: fluid.surface.vertices(), indices: fluid.surface.indices(), seconds: 0.0, bounding_box: fluid.show_box.then_some(fluid.bounds) };
        let entity = t.commands.spawn((drawn, Transform::default(), shown, ChildOf(parent))).id();
        t.fluids.0.push(FluidShown { object: fluid.object, surface: fluid.surface, entity, bounds: fluid.bounds, shown: !fluid.hidden, since_drawn: 0.0, seconds: 0.0 });
    }
}

#[derive(SystemParam)]
pub(super) struct FluidParams<'w, 's> {
    fluids: ResMut<'w, Fluids>,
    play: ResMut<'w, Play>,
    cameras: Query<'w, 's, &'static Transform, With<SceneView>>,
    projections: Query<'w, 's, &'static Projection, With<SceneView>>,
    commands: Commands<'w, 's>,
    drawn: Query<'w, 's, &'static mut FluidDrawn>,
    times: ResMut<'w, FrameTimes>,
}

pub(super) fn present_fluids(mut t: FluidParams) {
    let started = std::time::Instant::now();
    update_fluids(&mut t);
    t.times.add("fluids", started);
}

fn update_fluids(t: &mut FluidParams) {
    let Some(world) = t.play.world_mut() else { return };
    let plings = world.take_plings();
    for edited in world.take_fluid_inits() {
        let Some(fluid) = t.fluids.0.iter_mut().find(|fluid| fluid.object == edited.object) else { continue };
        let Ok(drawn) = t.drawn.get(fluid.entity) else { continue };
        fluid.surface.reinitialize(edited.surface);
        fluid.bounds = edited.bounds;
        let rebuilt = FluidDrawn { images: drawn.images.clone(), vertices: fluid.surface.vertices(), indices: fluid.surface.indices(), seconds: fluid.seconds, bounding_box: edited.show_box.then_some(edited.bounds) };
        t.commands.entity(fluid.entity).remove::<FluidDrawn>().insert(rebuilt);
    }
    if t.fluids.0.is_empty() {
        return;
    }
    let step = if world.game_paused() { 0.0 } else { world.step() };
    if t.cameras.iter().next().is_none() {
        return;
    }
    let in_frustum = frustum_test(&t.cameras, &t.projections, world.origin());
    for fluid in &mut t.fluids.0 {
        for pling in plings.iter().filter(|pling| pling.surface == fluid.object) {
            fluid.surface.pling(pling.position, pling.strength, pling.radius);
        }
        if let Some(actor) = world.actor(fluid.object) {
            let shown = !(actor.gone || actor.hidden());
            if shown != fluid.shown {
                fluid.shown = shown;
                t.commands.entity(fluid.entity).try_insert(if shown { Visibility::Inherited } else { Visibility::Hidden });
            }
        }
        let (min, max) = (Vec3::from(to_bevy(fluid.bounds.0)), Vec3::from(to_bevy(fluid.bounds.1)));
        let in_view = in_frustum(Some((min.min(max), min.max(max))));
        let drawn = fluid.shown && in_view;
        fluid.since_drawn = if drawn { 0.0 } else { fluid.since_drawn + step };
        if step <= 0.0 {
            continue;
        }
        let touchers = world.fluid_touchers(fluid.object);
        fluid.surface.tick(step, fluid.since_drawn <= 1.0, touchers);
        fluid.seconds += step;
        if drawn && let Ok(mut handed) = t.drawn.get_mut(fluid.entity) {
            fluid.surface.vertices_into(&mut handed.vertices);
            handed.seconds = fluid.seconds;
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/fluids.rs"]
mod tests;
