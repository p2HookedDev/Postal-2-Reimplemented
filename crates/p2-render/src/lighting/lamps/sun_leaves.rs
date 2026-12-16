use std::sync::Arc;

use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::prelude::{Commands, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::{Buffer, BufferInitDescriptor, BufferUsages};
use bevy::render::renderer::RenderDevice;
use bevy::render::{Render, RenderApp, RenderSystems};
use p2_assets::Model;
use p2_render_cpu::{LightEffect, MeshLight, leaf_lights};
use rustc_hash::FxHashMap;

use crate::lighting::actor_light::LightEnvironment;
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::view::ShownScene;

const LABEL: &str = "sun leaves";
// Matches `sun_leaves.wesl`.
const LEAF: u32 = 0x8000_0000;
const SUNLIT: u32 = 1;

/// One BSP node in scene space: a point is in front when `dot(plane.xyz, point) >= plane.w`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SunNode {
    plane: [f32; 4],
    next: [u32; 4],
}

const OPEN: SunNode = SunNode { plane: [0.0; 4], next: [LEAF | SUNLIT, LEAF | SUNLIT, 0, 0] };

/// The editor lists a sun in every leaf of its zone (every leaf when it sits in a sky zone); a leaf without one gets no sun.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct SunLeaves {
    nodes: Arc<[SunNode]>,
    source: Option<(Arc<LightEnvironment>, Arc<StaticCollision>)>,
}

impl Default for SunLeaves {
    fn default() -> Self {
        Self { nodes: Arc::from([OPEN]), source: None }
    }
}

#[derive(Resource)]
pub(super) struct SunLeafBuffer {
    pub(super) buffer: Buffer,
    nodes: Arc<[SunNode]>,
}

pub(super) struct SunLeavesPlugin;

impl Plugin for SunLeavesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SunLeaves>();
        app.add_systems(PostUpdate, follow_leaves);
        app.add_plugins(ExtractResourcePlugin::<SunLeaves>::default());
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.add_systems(Render, upload_leaves.in_set(RenderSystems::PrepareResources));
    }
}

fn sun_nodes(model: &Model, lights: &FxHashMap<i32, MeshLight>, origin: Vec3) -> Vec<SunNode> {
    let is_sun = |light: &i32| lights.get(light).is_some_and(|light| light.effect == LightEffect::Sunlight && !light.special_lit);
    let sunlit = |leaf: i32| usize::try_from(leaf).ok().filter(|&leaf| leaf < model.leaves.len()).is_none_or(|leaf| leaf_lights(model, &[leaf]).iter().any(is_sun));
    let next = |child: Option<usize>, leaf: i32| child.map_or(LEAF | u32::from(sunlit(leaf)), |child| child as u32);
    model
        .nodes
        .iter()
        .map(|node| {
            let [x, y, z, d] = node.plane;
            let normal = Vec3::from(p2_bevy_assets::to_bevy([x, y, z]));
            SunNode { plane: [normal.x, normal.y, normal.z, d + normal.dot(origin)], next: [next(node.front, node.leaves[1]), next(node.back, node.leaves[0]), 0, 0] }
        })
        .collect()
}

fn follow_leaves(shown: Option<Res<ShownScene>>, level: Res<LevelCollision>, mut leaves: ResMut<SunLeaves>) {
    let found = shown.as_deref().and_then(|shown| Some((shown, shown.lighting.clone()?))).zip(level.0.clone());
    let same = |(environment, collision): &(Arc<LightEnvironment>, Arc<StaticCollision>)| found.as_ref().is_some_and(|((_, held_environment), held_collision)| Arc::ptr_eq(environment, held_environment) && Arc::ptr_eq(collision, held_collision));
    if leaves.source.as_ref().map_or(found.is_none(), same) {
        return;
    }
    let nodes = found.as_ref().map(|((shown, environment), collision)| sun_nodes(&collision.model, &environment.lights, shown.origin)).filter(|nodes| !nodes.is_empty()).unwrap_or_else(|| vec![OPEN]);
    *leaves = SunLeaves { nodes: nodes.into(), source: found.map(|((_, environment), collision)| (environment, collision)) };
}

fn upload_leaves(leaves: Res<SunLeaves>, held: Option<Res<SunLeafBuffer>>, device: Res<RenderDevice>, mut commands: Commands) {
    if held.is_some_and(|held| Arc::ptr_eq(&held.nodes, &leaves.nodes)) {
        return;
    }
    let buffer = device.create_buffer_with_data(&BufferInitDescriptor { label: Some(LABEL), contents: bytemuck::cast_slice(&leaves.nodes), usage: BufferUsages::STORAGE });
    commands.insert_resource(SunLeafBuffer { buffer, nodes: leaves.nodes.clone() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2_assets::{BspNode, Leaf};

    fn point_sunlit(nodes: &[SunNode], point: Vec3) -> bool {
        let mut index = 0;
        loop {
            let node = nodes[index];
            let front = Vec3::from_slice(&node.plane[..3]).dot(point) >= node.plane[3];
            let next = node.next[usize::from(!front)];
            if next & LEAF != 0 {
                return next & SUNLIT != 0;
            }
            index = next as usize;
        }
    }

    #[test]
    fn only_leaves_listing_a_sun_are_sunlit_in_scene_space() {
        let sun = MeshLight { effect: LightEffect::Sunlight, ..MeshLight::default() };
        let lamp = MeshLight::default();
        let lights = FxHashMap::from_iter([(7, sun), (9, lamp)]);
        let leaf = |permeating| Leaf { zone: 0, permeating, volumetric: -1, visible_zones: 0 };
        let node = BspNode {
            plane: [0.0, 1.0, 0.0, 100.0],
            node_flags: 0,
            vert_pool: 0,
            surface: 0,
            back: None,
            front: None,
            coplanar: None,
            collision_bound: None,
            render_bound: None,
            zones: [0; 2],
            num_vertices: 0,
            leaves: [1, 0],
            section: None,
            first_vertex: 0,
            light_map: None,
        };
        let model = Model { nodes: vec![node], leaves: vec![leaf(0), leaf(2)], lights: vec![7, 0, 9, 0], ..Model::default() };
        let origin = Vec3::new(0.0, 0.0, 50.0);
        let nodes = sun_nodes(&model, &lights, origin);
        assert!(point_sunlit(&nodes, Vec3::new(0.0, 0.0, 151.0)));
        assert!(!point_sunlit(&nodes, Vec3::new(0.0, 0.0, 149.0)));
        assert!(point_sunlit(&[OPEN], Vec3::ZERO));
    }
}
