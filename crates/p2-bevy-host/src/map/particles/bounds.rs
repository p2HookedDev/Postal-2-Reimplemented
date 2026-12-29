use bevy::ecs::change_detection::DetectChangesMut;

use super::*;

const DRAWN_REACH: f32 = 2.0;

pub(super) fn particles_box(p: &ParticleActor, owner: Owner) -> Option<(Vec3, Vec3)> {
    (p.draws.iter().zip(p.simulation.emitters()))
        .filter_map(|(draw, emitter)| {
            let reach = match (draw.mesh_reach, emitter.props().kind) {
                (Some(reach), _) => reach,
                (None, EmitterKind::Mesh) => return None,
                (None, _) => DRAWN_REACH,
            };
            let (min, max) = emitter.bounds(owner, reach)?;
            Some((Vec3::from(to_bevy(min)), Vec3::from(to_bevy(max))))
        })
        .reduce(|(lo, hi), (min, max)| (lo.min(min), hi.max(max)))
}

/// A step that moves the simulation measures the box again; a move the simulation does not see has to do it here.
pub(super) fn move_bounds(p: &mut ParticleActor, turn: &Turn) {
    if p.turn.owner != turn.owner && (turn.step.is_none() || *p.simulation.owner() == turn.owner) {
        p.bounds = particles_box(p, turn.owner);
    }
}

pub(super) fn set_overlay(commands: &mut Commands, p: &mut ParticleActor, draw: Option<hud::canvas_actors::CanvasEmitter>, origin: Vec3) {
    if draw.is_some() && p.overlay.is_none() {
        p.zone_box = None;
        commands.entity(p.parent).remove::<(ZoneCulled, LayeredByZone)>().insert(Visibility::Inherited);
    }
    p.overlay = draw.map(|draw| draw.slot);
    let view = draw.and_then(|draw| draw.view);
    if p.canvas_view != view {
        commands.entity(p.parent).insert(canvas_transform(view, origin));
        p.canvas_view = view;
    }
}

pub(super) fn canvas_transform(view: Option<Mat4>, origin: Vec3) -> Transform {
    let mut transform = Transform::from_matrix(view.unwrap_or(Mat4::IDENTITY));
    transform.translation += origin;
    transform
}

pub(super) fn canvas_facing(camera: &Transform, view: Option<Mat4>, origin: Vec3) -> p2_particles::View {
    let local = camera.with_translation(camera.translation - origin);
    camera_view(&view.map_or(local, |view| Transform::from_matrix(view.inverse() * local.to_matrix())), Vec3::ZERO)
}

pub(super) fn apply_zone(commands: &mut Commands, culled: &mut Query<&mut ZoneCulled>, p: &mut ParticleActor, (leaves, here): (Option<&Model>, Vec3)) {
    if p.overlay.is_none()
        && let (Some(model), Some((min, max))) = (leaves, p.bounds)
        && p.zone_box != Some([min, max, here])
    {
        p.zone_box = Some([min, max, here]);
        let (min, max) = (min.min(here), max.max(here));
        let margin = Vec3::splat(OCCLUSION_MARGIN);
        let (min, max) = (to_bevy((min - margin).to_array()), to_bevy((max + margin).to_array()));
        let zones = p2_collision::box_zones(model, min.into(), max.into());
        match culled.get_mut(p.parent) {
            Ok(mut held) if held.zones == zones && held.only_from.is_none() => {
                let held = held.bypass_change_detection();
                (held.min, held.max) = (min, max);
            }
            Ok(mut held) => *held = ZoneCulled { zones, min, max, only_from: None },
            Err(_) => {
                commands.entity(p.parent).insert((ZoneCulled { zones, min, max, only_from: None }, LayeredByZone));
            }
        }
    }
}
