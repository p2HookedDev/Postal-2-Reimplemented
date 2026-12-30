use super::{channel_count, decodable, pcm_format_trimmed};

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
    assert!(channel_count(&std::sync::Arc::from(file.clone())).is_none());
    let trimmed = pcm_format_trimmed(file.clone());
    assert_eq!(trimmed.len(), file.len() - 14);
    assert!(channel_count(&std::sync::Arc::from(trimmed)).is_some());
}

#[test]
fn a_broken_song_does_not_open() {
    assert!(channel_count(&std::sync::Arc::from(&b"OggS and the rest of the stream"[..])).is_none());
}
