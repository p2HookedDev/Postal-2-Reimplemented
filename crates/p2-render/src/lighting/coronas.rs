use bevy::app::{App, Plugin, Update};
use bevy::asset::Handle;
use bevy::camera::visibility::Visibility;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::entity::EntityHashMap;
use bevy::ecs::prelude::{ChildOf, Commands, Component, Entity, Query, Res, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::Local;
use bevy::image::Image;
use bevy::math::{Mat3, Quat, Vec3};
use bevy::time::{Real, Time};
use bevy::transform::components::Transform;
use p2_bevy_assets::{to_bevy, unreal_transform};
use p2_math::{Rotator, Vector};
use p2_render_cpu::corona::{Coronas, corona_color, fade_delta, non_square, non_square_scale, size_factor, within_light_radius};
use crate::world::components::SceneView;
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;
use crate::lighting::corona_pass::CoronaPassPlugin;
use crate::world::scene::{LayeredByZone, ZoneCulled};

#[derive(Component, Clone)]
#[require(CoronaColor)]
pub struct CoronaLook {
    pub image: Handle<Image>,
    pub origin: Vec3,
    pub location: Vector,
    pub rotation: Rotator,
    pub size: f32,
    pub draw_scale3d: [f32; 3],
    pub hue: u8,
    pub saturation: u8,
    pub sizes: Option<(f32, f32)>,
    pub light_radius: f32,
}

#[derive(Component, Clone, Copy)]
pub struct CoronaPlace {
    pub gone: bool,
    pub location: Vector,
    pub rotation: Rotator,
    pub blocked: bool,
}

#[derive(Component, Clone, Copy, Default, PartialEq)]
pub(crate) struct CoronaColor(pub(crate) [f32; 3]);

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CoronaSystems;

pub(crate) struct CoronaPlugin;

impl Plugin for CoronaPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(CoronaPassPlugin)
            .init_resource::<FrameFacts>()
            .configure_sets(Update, CoronaSystems.after(crate::effects::sprites::SpriteSystems))
            .add_systems(Update, draw_coronas.in_set(CoronaSystems));
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn draw_coronas(
    mut commands: Commands,
    collision: Res<LevelCollision>,
    time: Res<Time<Real>>,
    views: Query<&SceneView>,
    mut quads: Query<(Entity, &CoronaLook, &CoronaPlace, &mut CoronaColor, &mut Transform, &mut Visibility, &ChildOf)>,
    mut zones: Query<(&Visibility, Option<&mut ZoneCulled>), Without<CoronaLook>>,
    mut coronas: Local<Coronas<Entity>>,
    mut lit: Local<EntityHashMap<f32>>,
    facts: Res<FrameFacts>,
) {
    let Some(view) = views.iter().next() else { return };
    let model = collision.model();
    let model = model.filter(|model| !model.leaves.is_empty());
    if let Some(model) = model {
        for (_, _, place, .., parent) in &quads {
            let at: [f32; 3] = place.location.into();
            match zones.get_mut(parent.parent()) {
                Ok((_, Some(culled))) if culled.min == at => {}
                Ok((_, Some(mut culled))) => {
                    let found = p2_collision::box_zones(model, at.into(), at.into());
                    if culled.zones == found && culled.only_from.is_none() {
                        let held = culled.bypass_change_detection();
                        (held.min, held.max) = (at, at);
                    } else {
                        *culled = ZoneCulled { zones: found, min: at, max: at, only_from: None };
                    }
                }
                _ => {
                    commands.entity(parent.parent()).insert((ZoneCulled { zones: p2_collision::box_zones(model, at.into(), at.into()), min: at, max: at, only_from: None }, LayeredByZone));
                }
            }
        }
    }
    let in_reach = |look: &CoronaLook, place: &CoronaPlace| {
        let eye = view.position - look.origin;
        within_light_radius(eye.distance(Vec3::from(to_bevy(place.location))), look.light_radius)
    };
    let zone_seen = |parent: &ChildOf| zones.get(parent.parent()).is_ok_and(|(shown, culled)| culled.is_some() && *shown != Visibility::Hidden);
    let seen = quads.iter().filter(|(_, look, place, .., parent)| !place.gone && !place.blocked && in_reach(look, place) && zone_seen(parent)).map(|(entity, ..)| entity);
    coronas.step(fade_delta(time.delta_secs()), seen, |_| true);
    lit.clear();
    lit.extend(coronas.lit());
    let coronas_shown = p2_handoff::show_bit_on(facts.show_flags, p2_handoff::SHOW_CORONAS);
    for (entity, look, place, mut drawn, mut transform, mut shown, _) in &mut quads {
        let Some(&bright) = lit.get(&entity).filter(|_| coronas_shown) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let translation = Vec3::from(to_bevy(place.location));
        let factor = size_factor((view.position - look.origin).distance(translation), look.sizes);
        let (facing, scale) = if non_square(look.draw_scale3d) {
            let axes = unreal_transform(place.location, place.rotation, Vector::from([1.0; 3]), Vector::from([0.0; 3])).rotation;
            let (x, y) = (axes * Vec3::X, -(axes * Vec3::Z));
            let front = view.rotation * Vec3::NEG_Z;
            (Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y))), non_square_scale(front.to_array().into(), x.to_array().into(), y.to_array().into()))
        } else {
            (view.rotation, 1.0)
        };
        let size = look.size * factor;
        let faced = Transform { translation, rotation: facing, scale: Vec3::new(size * look.draw_scale3d[0], size * look.draw_scale3d[1], 1.0) };
        let color = corona_color(look.hue, look.saturation, bright).map(|c| c * scale);
        transform.set_if_neq(faced);
        drawn.set_if_neq(CoronaColor(color));
        shown.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/lighting/coronas.rs"]
mod tests;
