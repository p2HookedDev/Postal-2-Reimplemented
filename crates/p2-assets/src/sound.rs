use std::ops::Range;

use p2_package::{Export, Package};

use crate::Error;
use crate::read::{invalid, lazy_bytes};

#[derive(Debug, Clone)]
pub struct Sound {
    pub file_type: String,
    pub data: Vec<u8>,
}

impl Sound {
    /// Length of a RIFF WAVE file: `data` size / `fmt ` byte rate; assumed to match the engine (unverified).
    pub fn duration(&self) -> Option<f32> {
        wave_duration(&self.data)
    }

    pub fn loops(&self) -> bool {
        riff_chunks(&self.data)
            .find(|(id, _)| id == b"smpl")
            .is_some_and(|(_, body)| self.data.get(body.start + 28..body.start + 32).is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) > 0))
    }
}

fn read_slice(data: &[u8]) -> impl FnMut(usize, &mut [u8]) + '_ {
    |at, buf| {
        if let Some(bytes) = data.get(at..at + buf.len()) {
            buf.copy_from_slice(bytes);
        }
    }
}

fn wave_duration(data: &[u8]) -> Option<f32> {
    wave_duration_by(data.len(), read_slice(data))
}

pub fn riff_chunks(data: &[u8]) -> impl Iterator<Item = ([u8; 4], Range<usize>)> + '_ {
    riff_chunks_by(data.len(), read_slice(data))
}

fn riff_chunks_by(file_len: usize, mut read: impl FnMut(usize, &mut [u8])) -> impl Iterator<Item = ([u8; 4], Range<usize>)> {
    let mut get = move |at: usize, buf: &mut [u8]| (at + buf.len() <= file_len).then(|| read(at, buf));
    let mut riff = [0u8; 12];
    let riff_wave = get(0, &mut riff).is_some() && &riff[0..4] == b"RIFF" && &riff[8..12] == b"WAVE";
    let mut at = 12;
    std::iter::from_fn(move || {
        let mut header = [0u8; 8];
        riff_wave.then_some(())?;
        get(at, &mut header)?;
        let [a, b, c, d, length @ ..] = header;
        let length = u32::from_le_bytes(length) as usize;
        let body = at + 8..at + 8 + length;
        at = body.end + (length & 1);
        Some(([a, b, c, d], body))
    })
}

pub fn wave_duration_by(file_len: usize, mut read: impl FnMut(usize, &mut [u8])) -> Option<f32> {
    let (mut fmt, mut size) = (None, None);
    for (id, body) in riff_chunks_by(file_len, &mut read) {
        match &id {
            b"fmt " => fmt = Some(body.start),
            b"data" => size = Some(body.len()),
            _ => {}
        }
    }
    let mut rate = [0u8; 4];
    let byte_rate = fmt.filter(|&at| at + 12 <= file_len).map(|at| {
        read(at + 8, &mut rate);
        u32::from_le_bytes(rate)
    });
    let byte_rate = byte_rate.filter(|&rate| rate > 0)?;
    Some(size? as f32 / byte_rate as f32)
}

pub fn read_sound_duration(pkg: &Package, file: &[u8], export: &Export) -> Result<Option<f32>, Error> {
    let mut r = pkg.native_reader(file, export)?;
    pkg.read_name(&mut r)?;
    Ok(wave_duration(lazy_bytes(&mut r)?))
}

pub fn read_sound(pkg: &Package, file: &[u8], export: &Export) -> Result<Sound, Error> {
    let mut r = pkg.native_reader(file, export)?;
    let file_type = pkg.name(pkg.read_name(&mut r)?).to_owned();
    let data = lazy_bytes(&mut r)?.to_vec();
    if !r.at_end() {
        return Err(invalid("sound end", r.pos()));
    }
    Ok(Sound { file_type, data })
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-assets/sound.rs"]
mod tests;
