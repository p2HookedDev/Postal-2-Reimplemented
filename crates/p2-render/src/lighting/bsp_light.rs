use p2_render_cpu::LightEffect;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut, With};
use bevy::ecs::system::SystemParam;
use bevy::light::{PointLight, SpotLight};
use bevy::camera::visibility::RenderLayers;
use bevy::transform::components::Transform;
use p2_render_cpu::MeshLight;

use crate::world::components::{OVERLAY_LAYERS, SKY_LAYER};
use crate::lighting::glow_lights::GlowLights;
use crate::lighting::lamps::place;
use crate::world::view::ShownScene;

#[derive(Component)]
pub struct DynamicLight;

pub(crate) enum BevyLight {
    Point(PointLight),
    Spot(SpotLight),
}

pub(crate) fn gpu_light(light: &MeshLight, level_brightness: f32) -> Option<BevyLight> {
    let [r, g, b] = light.color(level_brightness);
    let color = Color::LinearRgba(LinearRgba::rgb(r, g, b));
    let (intensity, range) = (4.0 * std::f32::consts::PI, light.world_radius());
    match light.effect {
        LightEffect::Sunlight => None,
        LightEffect::StaticSpot | LightEffect::Spotlight => Some(BevyLight::Spot(SpotLight {
            color,
            intensity,
            range,
            radius: 0.0,
            shadow_maps_enabled: false,
            contact_shadows_enabled: false,
            affects_lightmapped_mesh_diffuse: false,
            inner_angle: 0.0,
            outer_angle: (1.0 - f32::from(light.cone) / 256.0).acos(),
            ..SpotLight::default()
        })),
        effect => Some(BevyLight::Point(PointLight {
            color,
            intensity,
            range,
            shadow_depth_bias: f32::from(effect as u8),
            shadow_maps_enabled: false,
            contact_shadows_enabled: false,
            affects_lightmapped_mesh_diffuse: false,
            ..PointLight::default()
        })),
    }
}

#[derive(bevy::ecs::prelude::Resource, Default)]
pub struct FrameLights(Vec<MeshLight>);

impl FrameLights {
    pub fn publish(mut frame: ResMut<Self>, lights: &[MeshLight]) {
        if frame.0 != lights {
            frame.0.clear();
            frame.0.extend_from_slice(lights);
        }
    }
}

#[derive(SystemParam)]
pub(crate) struct DynamicLightList<'w> {
    script: Res<'w, FrameLights>,
    glows: Res<'w, GlowLights>,
}

impl DynamicLightList<'_> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &MeshLight> {
        self.script.0.iter().chain(&self.glows.0)
    }
}

impl std::ops::Index<usize> for DynamicLightList<'_> {
    type Output = MeshLight;

    fn index(&self, index: usize) -> &MeshLight {
        let script = &self.script.0;
        script.get(index).unwrap_or_else(|| &self.glows.0[index - script.len()])
    }
}

pub(crate) fn dynamic_lights(
    mut commands: Commands,
    frame: DynamicLightList,
    shown: Res<ShownScene>,
    mut existing: Query<(Entity, Option<&mut PointLight>, Option<&mut SpotLight>, &mut Transform), With<DynamicLight>>,
    mut by_kind: Local<LightsByKind>,
) {
    let level_brightness = shown.lighting.as_ref().map_or(1.0, |environment| environment.level_brightness);
    let lights = frame.iter().enumerate().filter(|(_, light)| light.dynamic).filter_map(|(index, light)| Some((index, gpu_light(light, level_brightness)?)));
    let LightsByKind { points, spots } = &mut *by_kind;
    for (index, gpu) in lights {
        let list = if matches!(gpu, BevyLight::Point(_)) { &mut *points } else { &mut *spots };
        list.push((index, gpu));
    }
    let (mut points, mut spots) = (points.drain(..), spots.drain(..));
    for (entity, point, spot, mut transform) in &mut existing {
        let next = if point.is_some() { points.next() } else { spots.next() };
        let Some((index, gpu)) = next else {
            commands.entity(entity).despawn();
            continue;
        };
        let light = &frame[index];
        transform.set_if_neq(place(light, shown.origin));
        match (gpu, point, spot) {
            (BevyLight::Point(new), Some(mut point), _) => {
                if (point.color, point.range, point.shadow_depth_bias) != (new.color, new.range, new.shadow_depth_bias) {
                    *point = new;
                }
            }
            (BevyLight::Spot(new), _, Some(mut spot))
                if (spot.color, spot.range, spot.outer_angle) != (new.color, new.range, new.outer_angle) => {
                    *spot = new;
                }
            _ => {}
        }
    }
    for (index, gpu) in points.chain(spots) {
        spawn(&mut commands, gpu, place(&frame[index], shown.origin));
    }
}

#[derive(Default)]
pub(crate) struct LightsByKind {
    points: Vec<(usize, BevyLight)>,
    spots: Vec<(usize, BevyLight)>,
}

fn spawn(commands: &mut Commands, gpu: BevyLight, place: Transform) {
    let layers = RenderLayers::from_layers(&[0, SKY_LAYER]).union(&RenderLayers::from_layers(&OVERLAY_LAYERS));
    match gpu {
        BevyLight::Point(point) => commands.spawn((DynamicLight, point, place, layers)),
        BevyLight::Spot(spot) => commands.spawn((DynamicLight, spot, place, layers)),
    };
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/lighting/bsp_light.rs"]
mod tests;
