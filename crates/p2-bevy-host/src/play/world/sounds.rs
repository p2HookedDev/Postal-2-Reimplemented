use super::*;

impl PlayWorld {
    pub(in crate::play) fn scene_position(&self, location: Vector) -> Vec3 {
        Vec3::from(to_bevy(location)) + self.origin
    }

    pub(in crate::play) fn level_position(&self, position: Vec3) -> Vector {
        p2_bevy_assets::scene_to_unreal(position, self.origin)
    }
}

/// `None` when Bevy cannot decode the file: `AudioSource::decoder` unwraps, so such a sound would panic when played.
pub(in crate::play) fn loaded_sound(path: &str, sound: p2_assets::Sound, sources: &mut Assets<AudioSource>) -> Option<LoadedSound> {
    let (duration, looping) = (sound.duration().unwrap_or(0.0), sound.loops());
    let bytes: Arc<[u8]> = pcm_format_trimmed(sound.data).into();
    let Some(channels) = channel_count(&bytes) else {
        bevy::log::warn!("sound {path}: {} file the audio decoder cannot open; not played", sound.file_type);
        return None;
    };
    Some(LoadedSound { source: sources.add(AudioSource { bytes: Arc::clone(&bytes) }), bytes, channels, duration, looping })
}

/// The decoder opens a PCM `fmt ` chunk only at 16, 18 or 40 bytes; retail also plays longer ones, whose extra
/// bytes PCM ignores.
fn pcm_format_trimmed(mut data: Vec<u8>) -> Vec<u8> {
    let Some((_, body)) = p2_assets::riff_chunks(&data).find(|(id, _)| id == b"fmt ") else { return data };
    let pcm = data.get(body.start..body.start + 2) == Some(&1u16.to_le_bytes()[..]);
    if !pcm || body.len() < 16 || matches!(body.len(), 16 | 18 | 40) {
        return data;
    }
    let end = (body.end + (body.len() & 1)).min(data.len());
    let cut = u32::try_from(end - (body.start + 16)).unwrap_or(u32::MAX);
    data.drain(body.start + 16..end);
    data[body.start - 4..body.start].copy_from_slice(&16u32.to_le_bytes());
    let riff = u32::from_le_bytes([data[4], data[5], data[6], data[7]]).saturating_sub(cut);
    data[4..8].copy_from_slice(&riff.to_le_bytes());
    data
}

pub(in crate::play) fn channel_count(bytes: &Arc<[u8]>) -> Option<std::num::NonZeroU16> {
    use rodio::Source;
    if !decodable(bytes) {
        return None;
    }
    let decoder = rodio::Decoder::builder().with_byte_len(bytes.len() as u64).with_data(std::io::Cursor::new(Arc::clone(bytes))).build().ok()?;
    Some(decoder.channels())
}

fn decodable(data: &[u8]) -> bool {
    if data.starts_with(b"OggS") {
        return true;
    }
    let mut format_ok = false;
    for (id, body) in p2_assets::riff_chunks(data) {
        match &id {
            b"fmt " => {
                let Some(fmt) = data.get(body.start..body.start + 8) else { return false };
                let (tag, channels) = (u16::from_le_bytes([fmt[0], fmt[1]]), u16::from_le_bytes([fmt[2], fmt[3]]));
                let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                format_ok = matches!(tag, 1 | 3 | 0xFFFE) && channels > 0 && rate > 0;
            }
            b"data" => return format_ok,
            _ => {}
        }
    }
    false
}

#[derive(Clone)]
pub(in crate::play) struct LoadedSound {
    pub(in crate::play) source: Handle<AudioSource>,
    pub(in crate::play) bytes: Arc<[u8]>,
    pub(in crate::play) channels: rodio::ChannelCount,
    pub(in crate::play) duration: f32,
    pub(in crate::play) looping: bool,
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/world/sounds.rs"]
mod tests;
