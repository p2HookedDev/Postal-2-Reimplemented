use bevy::app::{App, Plugin, Update};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers, Visibility};
use bevy::color::{Color, ColorToComponents};
use bevy::ecs::prelude::{Commands, Component, DetectChanges, DetectChangesMut, Query, Res, ResMut, Resource};
use bevy::light::NotShadowCaster;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::transform::components::Transform;
use p2_bevy_assets::to_bevy;
use p2_math::Vector;

use crate::world::components::CHILD_SCENE_LAYER;
use crate::world::view::ShownScene;

#[derive(Resource, Default)]
pub struct WorldLines(pub Vec<WorldLine>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldLine {
    pub from: Vector,
    pub to: Vector,
    pub color: [u8; 4],
}

#[derive(Component)]
struct WorldLineDraw(Handle<Mesh>);

pub(crate) struct WorldLinesPlugin;

impl Plugin for WorldLinesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldLines>().add_systems(Update, draw_world_lines);
    }
}

fn draw_world_lines(
    mut commands: Commands,
    lines: Res<WorldLines>,
    shown: Option<Res<ShownScene>>,
    mut drawn: Query<(&WorldLineDraw, &mut Transform, &mut Visibility)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let place = Transform::from_translation(shown.map_or(Vec3::ZERO, |shown| shown.origin));
    let Ok((draw, mut transform, mut visibility)) = drawn.single_mut() else {
        if !lines.0.is_empty() {
            let mesh = meshes.add(line_mesh(&lines.0));
            let material = materials.add(StandardMaterial { base_color: Color::WHITE, unlit: true, fog_enabled: false, ..Default::default() });
            commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material), place, Visibility::Inherited, RenderLayers::layer(CHILD_SCENE_LAYER), NoFrustumCulling, NotShadowCaster, WorldLineDraw(mesh)));
        }
        return;
    };
    transform.set_if_neq(place);
    visibility.set_if_neq(if lines.0.is_empty() { Visibility::Hidden } else { Visibility::Inherited });
    if lines.is_changed()
        && !lines.0.is_empty()
        && let Some(mut mesh) = meshes.get_mut(&draw.0)
    {
        *mesh = line_mesh(&lines.0);
    }
}

fn line_mesh(lines: &[WorldLine]) -> Mesh {
    let positions: Vec<[f32; 3]> = lines.iter().flat_map(|line| [to_bevy(line.from), to_bevy(line.to)]).collect();
    let colors: Vec<[f32; 4]> = lines
        .iter()
        .flat_map(|line| {
            let [r, g, b, a] = line.color;
            [Color::srgba_u8(r, g, b, a).to_linear().to_f32_array(); 2]
        })
        .collect();
    let mut mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; positions.len()]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/hud/world_lines.rs"]
mod tests;
