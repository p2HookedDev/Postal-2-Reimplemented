use p2_render_cpu::LightEffect;
use bevy::asset::{Assets, Handle};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::prelude::{Local, Res, ResMut};
use bevy::mesh::Mesh;
use p2_math::Vector;
use p2_render_cpu::MeshLight;

use p2_host::settings::Settings;
use crate::world::view::ShownScene;

pub struct TerrainSector {
    pub(crate) meshes: Vec<Handle<Mesh>>,
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) baked: Vec<[f32; 4]>,
    pub(crate) min: Vector,
    pub(crate) max: Vector,
}

pub(crate) fn reaches_box(light: &MeshLight, min: Vector, max: Vector) -> bool {
    if light.effect == LightEffect::Sunlight {
        return true;
    }
    let distance_squared: f32 = (0..3).map(|i| (light.location[i] - light.location[i].clamp(min[i], max[i])).powi(2)).sum();
    distance_squared <= light.world_radius().powi(2)
}

pub(crate) fn lit_colors(baked: &[[f32; 4]], positions: &[[f32; 3]], normals: &[[f32; 3]], lights: &[(&MeshLight, [f32; 3])], out: &mut Vec<[f32; 4]>) {
    out.clear();
    out.extend(baked.iter().zip(positions).zip(normals).map(|((&[r, g, b, a], &position), &normal)| {
        let mut color = [r, g, b];
        for (light, light_color) in lights {
            let intensity = light.sample_intensity(position.into(), normal.into());
            if intensity > 0.0 {
                for (channel, add) in color.iter_mut().zip(light_color) {
                    *channel += add * 0.5 * intensity;
                }
            }
        }
        let [r, g, b] = color.map(|c| c.min(1.0));
        [r, g, b, a]
    }));
}

#[derive(Default)]
pub(crate) struct TerrainLight {
    lights: Vec<MeshLight>,
    lit: Vec<bool>,
    buffer: Vec<[f32; 4]>,
}

pub(crate) fn light_terrain(
    frame: crate::lighting::bsp_light::DynamicLightList,
    shown: Res<ShownScene>,
    settings: Option<Res<Settings>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut state: Local<TerrainLight>,
) {
    let Some(environment) = shown.lighting.as_ref() else { return };
    let TerrainLight { lights: last_lights, lit, buffer } = &mut *state;
    if shown.is_changed() {
        last_lights.clear();
        lit.clear();
    }
    if settings.as_deref().is_some_and(Settings::modern_graphics) || last_lights.iter().eq(frame.iter()) {
        return;
    }
    last_lights.clear();
    last_lights.extend(frame.iter().copied());
    lit.resize(environment.terrain.len(), false);
    let lights: Vec<(&MeshLight, [f32; 3])> =
        frame.iter().filter(|light| light.dynamic).map(|light| (light, light.color(environment.level_brightness))).collect();
    let mut reaching: Vec<(&MeshLight, [f32; 3])> = Vec::new();
    for (sector, was_lit) in environment.terrain.iter().zip(lit.iter_mut()) {
        reaching.clear();
        reaching.extend(lights.iter().filter(|(light, _)| reaches_box(light, sector.min, sector.max)).copied());
        if reaching.is_empty() && !*was_lit {
            continue;
        }
        let colors = if reaching.is_empty() {
            &sector.baked[..]
        } else {
            lit_colors(&sector.baked, &sector.positions, &sector.normals, &reaching, buffer);
            &buffer[..]
        };
        for handle in &sector.meshes {
            if let Some(mut mesh) = meshes.get_mut(handle) {
                p2_host::frame_times::mesh_written(p2_host::frame_times::MeshWrite::TerrainLight);
                p2_bevy_assets::set_vertex_colors(&mut mesh, colors);
            }
        }
        *was_lit = !reaching.is_empty();
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/lighting/terrain_light.rs"]
mod tests;
