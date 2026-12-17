use std::sync::Arc;
use bevy::asset::AssetId;
use bevy::ecs::prelude::{Query, Res, ResMut, Resource, With, Without};
use bevy::math::Vec3;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::BufferId;
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::view::ExtractedView;
use super::sun_squares::SUN_SQUARES;
use super::{LampAtlas, LampBrightness};
use super::book::{LAMPS_AT, STATES_HEAD_BYTES, StatesData, StatesHead, squares_bytes};
use super::atlas::LampBake;
use super::atlas_draw::CubeAtlasState;
use crate::gpu::screen_pass::shader_bytes;
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;

const FADE_START: f32 = 21.0;
const FADE_END: f32 = 30.0;

#[derive(Resource, Default)]
pub(super) struct LampStates {
    key: Option<(usize, AssetId<ShaderBuffer>)>,
    data: StatesData,
    written: Option<(BufferId, StatesHead)>,
}

impl LampStates {
    fn follow(&mut self, bake: &Arc<LampBake>, states: AssetId<ShaderBuffer>) {
        let key = (Arc::as_ptr(bake).addr(), states);
        if self.key != Some(key) {
            self.key = Some(key);
            self.data = StatesData::new(bake.places().len());
            self.written = None;
        }
    }
}

pub(crate) fn eye_fade(position: Vec3, radius: f32, eye: Vec3) -> f32 {
    let reach = (position - eye).length() * (1.0 / (radius * radius)).sqrt();
    let t = ((reach - FADE_START) / (FADE_END - FADE_START)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

pub(super) fn write_lamp_states(
    (atlas, brightness, cube): (Res<LampAtlas>, Res<LampBrightness>, Res<CubeAtlasState>),
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    views: Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>,
    queue: Res<RenderQueue>,
    mut states: ResMut<LampStates>,
) {
    let Some(view) = views.iter().next().filter(|view| view.viewport.w > 0) else { return };
    let (Some(bake), Some(book)) = (&atlas.bake, &atlas.book) else { return };
    let Some(gpu) = storage.get(&book.states) else { return };
    states.follow(bake, book.states.id());
    let eye = view.world_from_view.translation().extend(1.0);
    let head = StatesHead { eye, light_scale: atlas.light_scale };
    let states = &mut *states;
    let squares_moved = states.data.take_sun(cube.square_records(), cube.sun_drawn & ((1 << SUN_SQUARES) - 1) != 0, cube.sun_tiles());
    let mut lamps_changed = false;
    if brightness.values.len() == states.data.lamps.len() {
        for (state, &value) in states.data.lamps.iter_mut().zip(&brightness.values) {
            lamps_changed |= state.brightness != value;
            state.brightness = value;
        }
    }
    for (lamp, state) in (0u32..).zip(states.data.lamps.iter_mut()) {
        let (tile, side) = cube.published.get(&lamp).map_or((0, 0), |tile| (tile.corner.x | tile.corner.y << 16, tile.side));
        lamps_changed |= (state.tile, state.side) != (tile, side);
        (state.tile, state.side) = (tile, side);
    }
    let id = gpu.buffer.id();
    let new_buffer = states.written.is_none_or(|(written, _)| written != id);
    if new_buffer || states.written.is_some_and(|(_, was)| was != head) {
        for (state, &(position, radius)) in states.data.lamps.iter_mut().zip(bake.places()) {
            let fade = eye_fade(position, radius, eye.truncate());
            lamps_changed |= state.fade != fade;
            state.fade = fade;
        }
        queue.write_buffer(&gpu.buffer, 0, &shader_bytes(&head));
    }
    if new_buffer || squares_moved {
        queue.write_buffer(&gpu.buffer, STATES_HEAD_BYTES, &squares_bytes(&states.data));
    }
    if new_buffer || lamps_changed {
        queue.write_buffer(&gpu.buffer, LAMPS_AT, &shader_bytes(&states.data.lamps));
    }
    states.written = Some((id, head));
}
