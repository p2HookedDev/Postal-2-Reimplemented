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
    if !opens(&bytes) {
        bevy::log::warn!("sound {path}: {} file the audio decoder cannot open; not played", sound.file_type);
        return None;
    }
    Some(LoadedSound { source: sources.add(AudioSource { bytes: Arc::clone(&bytes) }), bytes, duration, looping })
}

/// The decoder opens a PCM `fmt ` chunk only at 16, 18 or 40 bytes; retail also plays longer ones, whose extra bytes
/// PCM ignores.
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

pub(in crate::play) fn opens(bytes: &Arc<[u8]>) -> bool {
    decodable(bytes) && rodio::Decoder::builder().with_byte_len(bytes.len() as u64).with_data(std::io::Cursor::new(Arc::clone(bytes))).build().is_ok()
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
    pub(in crate::play) duration: f32,
    pub(in crate::play) looping: bool,
}

#[cfg(test)]
mod tests {
    use super::{decodable, opens, pcm_format_trimmed};

    fn wav(tag: u16, channels: u16, rate: u32) -> Vec<u8> {
        let mut body = b"WAVEfmt ".to_vec();
        body.extend(16u32.to_le_bytes());
        body.extend(tag.to_le_bytes());
        body.extend(channels.to_le_bytes());
        body.extend(rate.to_le_bytes());
        body.extend([0; 8]);
        body.extend(b"data");
        body.extend(0u32.to_le_bytes());
        let mut file = b"RIFF".to_vec();
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(body);
        file
    }

    #[test]
    fn only_files_the_decoder_opens_are_decodable() {
        assert!(decodable(&wav(1, 1, 22050)));
        assert!(decodable(&wav(3, 2, 44100)));
        assert!(decodable(b"OggS and the rest of the stream"));
        assert!(!decodable(&wav(0x11, 1, 22050)));
        assert!(!decodable(&wav(0x55, 1, 22050)));
        assert!(!decodable(&wav(1, 0, 22050)));
        assert!(!decodable(&wav(1, 1, 0)));
        assert!(!decodable(b"ID3 an mp3 file"));
    }

    #[test]
    fn a_long_pcm_format_chunk_opens_once_trimmed() {
        let mut body = b"WAVEfmt ".to_vec();
        body.extend(30u32.to_le_bytes());
        for field in [1u16, 1] {
            body.extend(field.to_le_bytes());
        }
        body.extend(22050u32.to_le_bytes());
        body.extend(22050u32.to_le_bytes());
        for field in [1u16, 8, 12] {
            body.extend(field.to_le_bytes());
        }
        body.extend([0; 12]);
        body.extend(b"data");
        body.extend(5u32.to_le_bytes());
        body.extend([128, 140, 120, 128, 130]);
        let mut file = b"RIFF".to_vec();
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(body);
        assert!(!opens(&std::sync::Arc::from(file.clone())));
        let trimmed = pcm_format_trimmed(file.clone());
        assert_eq!(trimmed.len(), file.len() - 14);
        assert!(opens(&std::sync::Arc::from(trimmed)));
    }

    #[test]
    fn a_broken_song_does_not_open() {
        assert!(!opens(&std::sync::Arc::from(&b"OggS and the rest of the stream"[..])));
    }
}
