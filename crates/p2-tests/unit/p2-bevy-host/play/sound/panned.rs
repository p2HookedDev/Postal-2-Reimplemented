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
fn the_direct_gain_follows_the_pan_even_when_the_room_is_silent() {
    let source = PannedSound { bytes: mono_wave(&[16384; 3]), pan: Pan::default() };
    let mut decoder = source.decoder();
    source.pan.set_levels(SourceLevels { dry: 0.25, send: 0.75, high: 1.0 });
    source.pan.set(-1.0);
    assert_eq!([decoder.next(), decoder.next()], [Some(0.125), Some(0.0)]);
    source.pan.set(1.0);
    assert_eq!([decoder.next(), decoder.next()], [Some(0.0), Some(0.125)]);
    source.pan.set_levels(SourceLevels::DRY);
    assert_eq!([decoder.next(), decoder.next()], [Some(0.0), Some(0.5)]);
}

#[test]
fn the_wall_filter_keeps_the_two_sides_of_a_stereo_stream_separate() {
    let mut wave = crate::play::tests::stereo_silence();
    let at = wave.len() - 4;
    wave[at..].copy_from_slice(&[192, 128, 128, 192]);
    let source = PannedSound { bytes: wave.into(), pan: Pan::default() };
    source.pan.set_levels(SourceLevels { dry: 0.5, send: 0.0, high: 0.1 });
    let mut decoder = source.decoder();
    let left = decoder.next().unwrap();
    assert!(left > 0.0 && left < 0.25, "filtered left {left}");
    assert_eq!(decoder.next(), Some(0.0));
    assert!(decoder.next().is_some_and(|tail| tail > 0.0 && tail < left));
    assert_eq!(decoder.next(), Some(left));
}

fn muffled(channels: u16, samples: &[f32]) -> Panned<rodio::buffer::SamplesBuffer> {
    let inner = rodio::buffer::SamplesBuffer::new(NonZero::new(channels).unwrap(), NonZero::new(44100).unwrap(), samples.to_vec());
    let pan = Pan::default();
    pan.set_levels(SourceLevels { dry: 1.0, send: 0.0, high: 0.1 });
    Panned::new(inner, pan)
}

#[test]
fn a_third_channel_does_not_share_the_first_channels_filter() {
    let samples: Vec<_> = muffled(3, &[0.5, 0.0, 0.0, 0.0, 0.0, 0.5]).collect();
    assert_eq!(samples.len(), 6);
    assert_eq!([samples[1], samples[2], samples[4]], [0.0; 3]);
    assert!(samples[3] > 0.0 && samples[3] < samples[0]);
    assert_eq!(samples[0], samples[5]);
}

#[test]
fn seeking_to_silence_clears_the_previous_filter_tail_and_pending_ear() {
    let mut decoder = muffled(1, &[0.0, 0.5, 0.0]);
    assert!(decoder.nth(2).is_some_and(|sample| sample > 0.0));
    decoder.try_seek(Duration::ZERO).unwrap();
    assert_eq!([decoder.next(), decoder.next()], [Some(0.0); 2]);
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
