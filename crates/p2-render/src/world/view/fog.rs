use super::*;
use crate::world::scene::{ZoneFog, ZoneFogs};
use bevy::ecs::message::MessageReader;

pub(super) struct FogPlugin;

impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ZoneFogs>().add_systems(Update, blend_zone_fog.in_set(SceneViewSystems::Fog));
    }
}

fn blend_zone_fog(
    time: Res<Time>,
    mut shown: ResMut<ShownScene>,
    mut zone_fogs: MessageReader<ZoneFogs>,
    facts: Res<FrameFacts>,
    collision: Res<LevelCollision>,
    mut cameras: Query<(&SceneView, &mut DistanceFog, Option<&mut Camera>, Has<crate::world::world_pass::WorldCamera>)>,
) {
    if let Some(ZoneFogs(fogs)) = zone_fogs.read().last() {
        shown.fogs.clone_from(fogs);
    }
    let model = collision.model();
    let t = settle_step(time.delta_secs(), FOG_BLEND_SECONDS);
    for (view, mut fog, camera, main) in &mut cameras {
        let view_zone = model.and_then(|model| {
            let position = to_bevy(view.position - shown.origin);
            shown.fogs.get(usize::from(p2_collision::point_zone(model, position.into()))).copied().flatten()
        });
        if let Some(mut camera) = camera.filter(|_| main) {
            let wanted = view_zone.filter(|zone| zone.clear).map(|ZoneFog { color: [r, g, b], .. }| Color::srgb_u8(r, g, b).to_linear());
            let current = match camera.clear_color {
                ClearColorConfig::Custom(color) => Some(color.to_linear()),
                _ => None,
            };
            let blended = blend_clear(current, wanted, t);
            if blended != current {
                camera.clear_color = blended.map_or(ClearColorConfig::Default, |color| ClearColorConfig::Custom(color.into()));
            }
        }
        let zone = facts.volume_fog.or(view_zone).filter(|_| p2_handoff::show_bit_on(facts.show_flags, p2_handoff::SHOW_FOG));
        let target = zone.map(|zone| {
            let [r, g, b] = zone.color;
            (Color::srgb_u8(r, g, b).to_linear(), zone.start, zone.end.max(zone.start + 1.0))
        });
        let (start, end) = match fog.falloff {
            FogFalloff::Linear { start, end } => (start, end),
            _ => (0.0, 1.0),
        };
        let shown = (fog.color.to_linear(), start, end);
        let blended = blend_fog(shown, target, t);
        if blended != shown {
            let (color, start, end) = blended;
            fog.color = color.into();
            fog.falloff = FogFalloff::Linear { start, end };
        }
    }
}

/// Retail snaps zone fog at a zone crossing; ours fades in both looks.
const FOG_BLEND_SECONDS: f32 = 0.35;

/// Unlike retail, which switches at the zone crossing, the fog clear colour fades with the fog.
pub(super) fn blend_clear(shown: Option<LinearRgba>, target: Option<LinearRgba>, t: f32) -> Option<LinearRgba> {
    let (from, to) = (shown.unwrap_or(LinearRgba::BLACK), target.unwrap_or(LinearRgba::BLACK));
    let mix = |a: f32, b: f32| a + (b - a) * t;
    let blended = LinearRgba::rgb(mix(from.red, to.red), mix(from.green, to.green), mix(from.blue, to.blue));
    let near = [blended.red - to.red, blended.green - to.green, blended.blue - to.blue].iter().all(|d| d.abs() < 1.0 / 512.0);
    if near { target } else { Some(blended) }
}

pub(super) fn blend_fog(shown: (LinearRgba, f32, f32), target: Option<(LinearRgba, f32, f32)>, t: f32) -> (LinearRgba, f32, f32) {
    let (color, start, end) = shown;
    let landed = target.map_or(LinearRgba::NONE, |(to, _, _)| to);
    let (to, to_start, to_end) = target.unwrap_or((color.with_alpha(0.0), start, end));
    let (color, start, end) = if color.alpha <= 0.0 { (to.with_alpha(0.0), to_start, to_end) } else { (color, start, end) };
    let mix = |a: f32, b: f32| a + (b - a) * t;
    let blended = LinearRgba::new(mix(color.red, to.red), mix(color.green, to.green), mix(color.blue, to.blue), mix(color.alpha, to.alpha));
    let near = [blended.red - to.red, blended.green - to.green, blended.blue - to.blue, blended.alpha - to.alpha].iter().all(|d| d.abs() < 1.0 / 512.0);
    let (start, end) = (mix(start, to_start), mix(end, to_end));
    if near && (start - to_start).abs() < 1.0 && (end - to_end).abs() < 1.0 { (landed, to_start, to_end) } else { (blended, start, end) }
}
