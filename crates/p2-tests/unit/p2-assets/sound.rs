use super::{Sound, wave_duration_by};

fn wav(chunks: &[(&[u8; 4], Vec<u8>)]) -> Sound {
    let mut body = b"WAVE".to_vec();
    for (id, bytes) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(bytes);
    }
    let mut data = b"RIFF".to_vec();
    data.extend_from_slice(&(body.len() as u32).to_le_bytes());
    data.extend_from_slice(&body);
    Sound { file_type: "WAV".to_owned(), data }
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
    let mut fmt = vec![0; 16];
    fmt[8..12].copy_from_slice(&1000u32.to_le_bytes());
    let sound = wav(&[(b"fmt ", fmt), (b"data", vec![7; 500]), (b"smpl", vec![0; 36])]);
    let samples = 44..544;
    let mut touched = false;
    let duration = wave_duration_by(sound.data.len(), |at, buf| {
        touched |= at < samples.end && samples.start < at + buf.len();
        buf.copy_from_slice(&sound.data[at..at + buf.len()]);
    });
    assert_eq!(duration, Some(0.5));
    assert_eq!(duration, sound.duration());
    assert!(!touched);
    assert_eq!(wave_duration_by(10, |_, _| {}), None);
}
