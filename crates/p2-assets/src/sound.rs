use std::ops::Range;

use p2_package::{Export, Package};

use crate::Error;
use crate::read::{invalid, lazy_bytes};

const PS2_FILE_TYPE: &str = "PS2";

#[derive(Debug, Clone)]
pub struct Sound {
    pub file_type: String,
    pub data: Vec<u8>,
}

impl Sound {
    pub fn duration(&self) -> Option<f32> {
        sound_duration(&self.file_type, &self.data)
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

fn sound_duration(file_type: &str, data: &[u8]) -> Option<f32> {
    if file_type.eq_ignore_ascii_case(PS2_FILE_TYPE) {
        let seconds = f32::from_le_bytes(*data.get(4..)?.first_chunk()?);
        return (seconds.is_finite() && seconds >= 0.0).then_some(seconds);
    }
    wave_duration_by(data.len(), read_slice(data))
}

pub fn riff_chunks(data: &[u8]) -> impl Iterator<Item = ([u8; 4], Range<usize>)> + '_ {
    riff_chunks_by(data.len(), read_slice(data))
}

fn riff_chunks_by(file_len: usize, mut read: impl FnMut(usize, &mut [u8])) -> impl Iterator<Item = ([u8; 4], Range<usize>)> {
    let mut get = move |at: usize, buf: &mut [u8]| at.checked_add(buf.len()).is_some_and(|end| end <= file_len).then(|| read(at, buf));
    let mut riff = [0u8; 12];
    let riff_wave = get(0, &mut riff).is_some() && &riff[0..4] == b"RIFF" && &riff[8..12] == b"WAVE";
    let mut at = 12;
    std::iter::from_fn(move || {
        let mut header = [0u8; 8];
        riff_wave.then_some(())?;
        get(at, &mut header)?;
        let [a, b, c, d, length @ ..] = header;
        let length = u32::from_le_bytes(length) as usize;
        let body = at + 8..(at + 8).saturating_add(length);
        at = body.end.saturating_add(length & 1);
        Some(([a, b, c, d], body))
    })
}

pub fn wave_duration_by(file_len: usize, mut read: impl FnMut(usize, &mut [u8])) -> Option<f32> {
    let (mut fmt, mut size) = (None, None);
    for (id, body) in riff_chunks_by(file_len, &mut read) {
        let available = body.start..body.end.min(file_len);
        match &id {
            b"fmt " if fmt.is_none() => fmt = Some(available),
            b"data" if size.is_none() => size = Some(available.len()),
            _ => continue,
        }
        if fmt.is_some() && size.is_some() {
            break;
        }
    }
    let (fmt, size) = (fmt?, size?);
    let mut format = [0u8; 16];
    if fmt.len() < format.len() {
        return None;
    }
    read(fmt.start, &mut format);
    let [1, 0, c0, c1, r0, r1, r2, r3, .., b0, b1] = format else { return None };
    let channels = u64::from(u16::from_le_bytes([c0, c1]));
    let rate = u64::from(u32::from_le_bytes([r0, r1, r2, r3]));
    let sample_bits = u64::from(u16::from_le_bytes([b0, b1]));
    let bits_per_second = channels * rate * sample_bits;
    (bits_per_second > 0).then(|| size as f32 * 8.0 / bits_per_second as f32)
}

pub fn read_sound_duration(pkg: &Package, file: &[u8], export: &Export) -> Result<Option<f32>, Error> {
    let mut r = pkg.native_reader(file, export)?;
    let file_type = pkg.name(pkg.read_name(&mut r)?);
    Ok(sound_duration(file_type, lazy_bytes(&mut r)?))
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
