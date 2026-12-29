//! Keeps the storage allocation in Bevy so existing material bindings remain valid.
use bevy::app::App;
use bevy::asset::Handle;
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::BufferId;
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use p2_host::frame_stats::{Stat, add};
use std::marker::PhantomData;
use std::ops::Range;

pub(crate) trait RecordSource: Resource {
    const BUFFER: Handle<ShaderBuffer>;
    fn bytes(&self) -> &[u8];
}

pub(crate) fn install_record_stream<S: RecordSource>(app: &mut App) {
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.insert_resource(Stream::<S> { mirror: Mirror::default(), uploaded: None, marker: PhantomData })
            .add_systems(ExtractSchedule, extract_stream::<S>)
            .add_systems(Render, upload_stream::<S>.in_set(RenderSystems::PrepareResources));
    }
}

#[derive(Resource)]
struct Stream<S> {
    mirror: Mirror,
    uploaded: Option<BufferId>,
    marker: PhantomData<S>,
}

#[derive(Default)]
struct Mirror {
    bytes: Vec<u8>,
    dirty: Range<usize>,
}

pub(crate) fn changed_records(old: &[u8], new: &[u8]) -> Range<usize> {
    debug_assert!(new.len().is_multiple_of(16));
    if old.len() != new.len() {
        return 0..new.len();
    }
    let mut records = old.as_chunks::<16>().0.iter().zip(new.as_chunks::<16>().0);
    let Some(first) = records.position(|(a, b)| a != b) else { return 0..0 };
    let end = records.rposition(|(a, b)| a != b).map_or(first + 1, |last| first + 2 + last);
    first * 16..end * 16
}

impl Mirror {
    fn update(&mut self, now: &[u8]) {
        let span = changed_records(&self.bytes, now);
        if self.bytes.len() != now.len() {
            self.bytes.clear();
            self.bytes.extend_from_slice(now);
            self.dirty = span;
        } else if !span.is_empty() {
            self.bytes[span.clone()].copy_from_slice(&now[span.clone()]);
            // Another extraction can arrive before the binding is ready.
            self.dirty = if self.dirty.is_empty() { span } else { self.dirty.start.min(span.start)..self.dirty.end.max(span.end) };
        }
    }

    fn take(&mut self, replaced: bool) -> Range<usize> {
        let span = std::mem::take(&mut self.dirty);
        if replaced { 0..self.bytes.len() } else { span }
    }
}

fn extract_stream<S: RecordSource>(source: Extract<Res<S>>, mut stream: ResMut<Stream<S>>) {
    stream.mirror.update(source.bytes());
}

fn upload_stream<S: RecordSource>(mut stream: ResMut<Stream<S>>, buffers: Res<RenderAssets<GpuShaderBuffer>>, queue: Res<RenderQueue>) {
    let Some(buffer) = buffers.get(S::BUFFER.id()).map(|g| &g.buffer) else { return };
    let len = stream.mirror.bytes.len() as u64;
    if len == 0 || len > buffer.size() {
        return;
    }
    let replaced = stream.uploaded.replace(buffer.id()) != Some(buffer.id());
    let span = stream.mirror.take(replaced);
    add(Stat::RecordSaved, len - span.len() as u64);
    if !span.is_empty() {
        add(Stat::RecordBytes, span.len() as u64);
        queue.write_buffer(buffer, span.start as u64, &stream.mirror.bytes[span]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_upload_keeps_every_change_and_resends_on_replacement() {
        let mut mirror = Mirror::default();
        let mut data = [1; 16 * 5];
        mirror.update(&data);
        assert_eq!(mirror.take(false), 0..80);
        mirror.update(&data);
        assert!(mirror.take(false).is_empty());
        data[19] = 4;
        mirror.update(&data);
        data[60] = 3;
        mirror.update(&data);
        mirror.update(&data);
        assert_eq!(mirror.take(false), 16..64);
        assert_eq!(mirror.bytes, data);
        assert_eq!(mirror.take(true), 0..80);
        mirror.update(&data[..16]);
        assert_eq!(mirror.take(false), 0..16);
        mirror.update(&data);
        mirror.update(&[]);
        assert!(mirror.take(false).is_empty());
        mirror.update(&data);
        assert_eq!(mirror.take(false), 0..80);
    }
}
