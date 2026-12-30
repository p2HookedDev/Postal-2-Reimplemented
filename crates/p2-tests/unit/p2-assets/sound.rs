use super::{Sound, wave_duration_by};

fn wav(chunks: &[(&[u8; 4], Vec<u8>)]) -> Sound {
    let mut body = b"WAVE".to_vec();
    for (id, bytes) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(bytes);
        if bytes.len() % 2 != 0 {
            body.push(0);
        }
    }
    let mut data = b"RIFF".to_vec();
    data.extend_from_slice(&(body.len() as u32).to_le_bytes());
    data.extend_from_slice(&body);
    Sound { file_type: "WAV".to_owned(), data }
}

fn pcm(channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let wrong_byte_rate = 7u32;
    let mut fmt = 1u16.to_le_bytes().to_vec();
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&wrong_byte_rate.to_le_bytes());
    fmt.extend_from_slice(&(channels * bits / 8).to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    fmt
}

#[test]
fn a_sample_loop_makes_a_wav_loop() {
    let smpl = |loops: u32| {
        let mut bytes = vec![0; 36];
        bytes[28..32].copy_from_slice(&loops.to_le_bytes());
        bytes
    };
    assert!(wav(&[(b"data", vec![0; 4]), (b"smpl", smpl(1))]).loops());
    assert!(!wav(&[(b"data", vec![0; 4]), (b"smpl", smpl(0))]).loops());
    assert!(!wav(&[(b"data", vec![0; 4])]).loops());
}

#[test]
fn a_wav_duration_reads_only_chunk_headers() {
    let sound = wav(&[(b"fmt ", pcm(1, 1000, 8)), (b"data", vec![7; 500]), (b"smpl", vec![0; 36])]);
    let samples = 44..544;
    let mut reads = Vec::new();
    let duration = wave_duration_by(sound.data.len(), |at, buf| {
        assert!(at >= samples.end || at + buf.len() <= samples.start);
        assert!(!reads.contains(&at), "repeat read at {at}");
        reads.push(at);
        buf.copy_from_slice(&sound.data[at..at + buf.len()]);
    });
    assert_eq!(duration, Some(0.5));
    assert_eq!(duration, sound.duration());
    assert_eq!(wave_duration_by(10, |_, _| {}), None);
}

#[test]
fn a_wav_duration_comes_from_the_pcm_format_not_its_byte_rate() {
    for (channels, bits, seconds) in [(1, 8, 2.0), (2, 8, 1.0), (1, 16, 1.0), (2, 16, 0.5)] {
        let sound = wav(&[(b"fmt ", pcm(channels, 1000, bits)), (b"data", vec![0; 2000])]);
        assert_eq!(sound.duration(), Some(seconds), "{channels} channels, {bits} bits");
    }
}

#[test]
fn a_wav_duration_uses_the_first_format_and_data_chunks() {
    let sound = wav(&[
        (b"fmt ", pcm(1, 1000, 8)),
        (b"data", vec![0; 500]),
        (b"fmt ", pcm(2, 4000, 16)),
        (b"data", vec![0; 2000]),
    ]);
    assert_eq!(sound.duration(), Some(0.5));
}

#[test]
fn duration_finds_the_format_after_an_odd_sized_data_chunk() {
    let sound = wav(&[(b"data", vec![0; 125]), (b"fmt ", pcm(1, 1000, 8))]);
    assert_eq!(sound.duration(), Some(0.125));
}

#[test]
fn the_ps2_file_type_supplies_its_own_duration() {
    let mut sound = Sound { file_type: "ps2".to_owned(), data: vec![0; 4] };
    assert_eq!(sound.duration(), None);
    sound.data.extend_from_slice(&0.75f32.to_le_bytes());
    assert_eq!(sound.duration(), Some(0.75));
    sound.data[4..].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(sound.duration(), None);
}

#[test]
fn a_wav_duration_counts_only_the_data_in_the_file() {
    for declared in [4000, u32::MAX] {
        let mut sound = wav(&[(b"fmt ", pcm(1, 1000, 8)), (b"data", vec![0; 500])]);
        sound.data[40..44].copy_from_slice(&declared.to_le_bytes());
        assert_eq!(sound.duration(), Some(0.5), "{declared} bytes declared");
    }
}

#[test]
fn a_wav_without_a_valid_pcm_format_and_data_has_no_duration() {
    let data = || (b"data", vec![1; 500]);
    let mut adpcm = pcm(1, 1000, 8);
    adpcm[0] = 2;
    let short = pcm(1, 1000, 8)[..14].to_vec();
    for (case, fmt) in [
        ("not PCM", adpcm),
        ("short format", short),
        ("no channels", pcm(0, 1000, 8)),
        ("no sample rate", pcm(1, 0, 8)),
        ("no sample bits", pcm(1, 1000, 0)),
    ] {
        assert_eq!(wav(&[(b"fmt ", fmt), data()]).duration(), None, "{case}");
    }
    assert_eq!(wav(&[data()]).duration(), None);
    assert_eq!(wav(&[(b"fmt ", pcm(1, 1000, 8))]).duration(), None);
}
