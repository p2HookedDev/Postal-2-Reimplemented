use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bevy::asset::Asset;
use bevy::audio::{AudioSource, Decodable};
use bevy::reflect::TypePath;
use rodio::Source;

use super::reverb::{AirFilter, BUS, SendCursor};

const CENTRE: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SourceLevels {
    pub(super) dry: f32,
    pub(super) send: f32,
    pub(super) high: f32,
}

impl SourceLevels {
    pub(super) const DRY: Self = Self { dry: 1.0, send: 0.0, high: 1.0 };
}

struct Shared {
    right: AtomicU32,
    dry: AtomicU32,
    send: AtomicU32,
    high: AtomicU32,
}

#[derive(Clone)]
pub(crate) struct Pan(Arc<Shared>);

impl Default for Pan {
    fn default() -> Self {
        let level = |gain: f32| AtomicU32::new(gain.to_bits());
        let SourceLevels { dry, send, high } = SourceLevels::DRY;
        Self(Arc::new(Shared { right: level(CENTRE), dry: level(dry), send: level(send), high: level(high) }))
    }
}

impl Pan {
    pub(crate) fn set(&self, side: f32) {
        self.0.right.store(((side.clamp(-1.0, 1.0) + 1.0) * 0.5).to_bits(), Ordering::Relaxed);
    }

    fn gains(&self) -> [f32; 2] {
        let right = f32::from_bits(self.0.right.load(Ordering::Relaxed));
        [(1.0 - right).sqrt(), right.sqrt()]
    }

    pub(super) fn set_levels(&self, levels: SourceLevels) {
        self.0.dry.store(levels.dry.to_bits(), Ordering::Relaxed);
        self.0.send.store(levels.send.to_bits(), Ordering::Relaxed);
        self.0.high.store(levels.high.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn levels(&self) -> SourceLevels {
        let read = |value: &AtomicU32| f32::from_bits(value.load(Ordering::Relaxed));
        SourceLevels { dry: read(&self.0.dry), send: read(&self.0.send), high: read(&self.0.high) }
    }
}

#[derive(Asset, TypePath)]
pub(crate) struct PannedSound {
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) pan: Pan,
}

impl Decodable for PannedSound {
    type Decoder = Panned<<AudioSource as Decodable>::Decoder>;

    fn decoder(&self) -> Self::Decoder {
        let inner = AudioSource { bytes: Arc::clone(&self.bytes) }.decoder();
        Panned::new(inner, self.pan.clone())
    }
}

pub(crate) struct Panned<S> {
    inner: S,
    pan: Pan,
    right: Option<f32>,
    send: SendCursor,
    air: Box<[AirFilter]>,
    channel: usize,
    sum: f32,
}

impl<S: Source> Panned<S> {
    fn new(inner: S, pan: Pan) -> Self {
        let air = (0..inner.channels().get()).map(|_| AirFilter::default()).collect();
        Self { inner, pan, right: None, send: SendCursor::default(), air, channel: 0, sum: 0.0 }
    }
}

impl<S: Source> Iterator for Panned<S> {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        let input = self.inner.next()?;
        let levels = self.pan.levels();
        let sample = self.air[self.channel].run(input, levels.high, self.inner.sample_rate().get());
        self.sum += sample;
        self.channel += 1;
        if self.channel == self.air.len() {
            if BUS.active() {
                BUS.send(&mut self.send, self.sum / self.channel as f32 * levels.send);
            }
            self.sum = 0.0;
            self.channel = 0;
        }
        let sample = sample * levels.dry;
        if self.air.len() > 1 {
            return Some(sample);
        }
        let [left, right] = self.pan.gains();
        self.right = Some(sample * right);
        Some(sample * left)
    }
}

impl<S: Source> Source for Panned<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len().map(|samples| if self.air.len() == 1 { samples * 2 } else { samples })
    }

    fn channels(&self) -> rodio::ChannelCount {
        if self.air.len() == 1 { NonZero::<u16>::MIN.saturating_add(1) } else { self.inner.channels() }
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, position: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(position)?;
        self.right = None;
        self.air.fill_with(AirFilter::default);
        self.sum = 0.0;
        self.send = SendCursor::default();
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/sound/panned.rs"]
mod tests;
