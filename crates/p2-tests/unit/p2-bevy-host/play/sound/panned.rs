use super::*;

#[test]
fn a_sound_ahead_is_even_and_one_to_a_side_is_heard_on_that_side_only() {
    let pan = Pan::default();
    let [left, right] = pan.gains();
    assert!((left - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && (right - left).abs() < 1e-6);
    pan.set(1.0);
    assert_eq!(pan.gains(), [0.0, 1.0]);
    pan.set(-0.5);
    let [left, right] = pan.gains();
    assert!((left * left + right * right - 1.0).abs() < 1e-5 && left > right);
}

fn mono_wave(samples: &[i16]) -> Arc<[u8]> {
    let data: Vec<u8> = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let mut wave = Vec::new();
    wave.extend_from_slice(b"RIFF");
    wave.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    for field in [16u32, 1 | (1 << 16), 22050, 44100, 2 | (16 << 16)] {
        wave.extend_from_slice(&field.to_le_bytes());
    }
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wave.extend_from_slice(&data);
    wave.into()
}

#[test]
fn a_mono_sound_comes_out_in_two_channels_by_its_pan() {
    let pan = Pan::default();
    pan.set(1.0);
    let sound = PannedSound { bytes: mono_wave(&[16384, -16384]), pan };
    let decoder = sound.decoder();
    assert_eq!(decoder.channels().get(), 2);
    let samples: Vec<f32> = decoder.collect();
    assert_eq!(samples.len(), 4);
    assert_eq!([samples[0], samples[2]], [0.0, 0.0]);
    assert!((samples[1] - 0.5).abs() < 1e-3 && (samples[3] + 0.5).abs() < 1e-3);
}

#[test]
fn a_stereo_sound_keeps_both_channels_as_the_source_crosses_the_listener() {
    let pan = Pan::default();
    let mut wav = crate::play::tests::stereo_silence();
    let start = wav.len() - 4;
    wav[start..].copy_from_slice(&[192, 64, 96, 160]);
    let sound = PannedSound { bytes: wav.into(), pan: pan.clone() };
    let mut decoder = sound.decoder();
    assert_eq!(decoder.channels().get(), 2);
    pan.set(-1.0);
    assert_eq!([decoder.next(), decoder.next()], [Some(0.5), Some(-0.5)]);
    pan.set(1.0);
    assert_eq!([decoder.next(), decoder.next()], [Some(-0.25), Some(0.25)]);
    assert_eq!(decoder.next(), None);
}
