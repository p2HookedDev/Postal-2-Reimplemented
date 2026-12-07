use bevy::ecs::change_detection::DetectChangesMut;

use super::*;

const DRAWN_REACH: f32 = 2.0;

pub(super) fn particles_box(p: &ParticleActor) -> Option<(Vec3, Vec3)> {
    (p.draws.iter().enumerate())
        .filter_map(|(index, draw)| {
            let reach = match (draw.mesh_reach, p.simulation.emitters().get(index)?.props().kind) {
                (Some(reach), _) => reach,
                (None, EmitterKind::Mesh) => return None,
                (None, _) => DRAWN_REACH,
            };
            let (min, max) = p.simulation.bounds(index, reach)?;
            Some((Vec3::from(to_bevy(min)), Vec3::from(to_bevy(max))))
        })
        .reduce(|(lo, hi), (min, max)| (lo.min(min), hi.max(max)))
}

/// The overlay hook resets the draws' layers, so a changed slot sends the zone layering over them again.
pub(super) fn set_overlay(zones: &mut Query<&mut ZoneCulled>, p: &mut ParticleActor, overlay: Option<usize>) {
    if overlay != p.overlay && let Ok(mut held) = zones.get_mut(p.parent) {
        held.set_changed();
    }
    p.overlay = overlay;
}

pub(super) fn apply_zone(commands: &mut Commands, culled: &mut Query<&mut ZoneCulled>, p: &mut ParticleActor, (leaves, here): (Option<&Model>, Vec3)) {
    if let (Some(model), Some((min, max))) = (leaves, p.bounds)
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
