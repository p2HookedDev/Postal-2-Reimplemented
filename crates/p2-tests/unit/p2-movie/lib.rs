use super::*;

const RED: Rgba = [254, 0, 0, 255];
const GREY: Rgba = [128, 128, 128, 255];

#[test]
fn a_huge_frame_is_refused() {
    let mut data = vec![0x84, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 30, 0];
    data.extend(chunk(ID_INFO, 0, &[0xFF, 0xFF, 0xFF, 0xFF, 8, 0, 4, 0]));
    assert_eq!(RoqDecoder::new(&data).err(), Some(RoqError::BadSize { offset: 16, width: 0xFFFF, height: 0xFFFF }));
}

fn chunk(id: u16, arg: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&arg.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn movie(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x84, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 30, 0];
    out.extend(chunk(ID_INFO, 0, &[16, 0, 16, 0, 8, 0, 4, 0]));
    for c in chunks {
        out.extend_from_slice(c);
    }
    out
}

fn codebook() -> Vec<u8> {
    let mut p = vec![128, 128, 128, 128, 128, 128];
    p.extend([76, 76, 76, 76, 85, 255]);
    p.extend([0, 0, 0, 0, 1, 1, 1, 1]);
    chunk(ID_CODEBOOK, 0x0202, &p)
}

fn pixel(frame: &Frame, x: usize, y: usize) -> Rgba {
    let i = (y * 16 + x) * 4;
    frame.rgba[i..i + 4].try_into().unwrap()
}

#[test]
fn solid_colour_frame() {
    let data = movie(&[codebook(), chunk(0x1013, 0, &[1, 2, 3]), chunk(ID_VQ, 0, &[0x00, 0xAA, 1, 1, 1, 1])]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    assert_eq!((dec.width(), dec.height(), dec.frame_rate()), (16, 16, 30));
    let frame = dec.next_frame().unwrap().unwrap();
    assert_eq!(frame.rgba.len(), 16 * 16 * 4);
    assert!(frame.rgba.as_chunks::<4>().0.iter().all(|p| *p == RED));
    assert_eq!((frame.channels, frame.audio.len()), (0, 0));
    assert!(dec.next_frame().unwrap().is_none());
}

#[test]
fn motion_copy_frame() {
    let first = chunk(ID_VQ, 0, &[0x00, 0xAA, 1, 0, 0, 0]);
    let second = chunk(ID_VQ, 0x0800, &[0x00, 0x10, 0x88]);
    let data = movie(&[codebook(), first, second]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    let f0 = dec.next_frame().unwrap().unwrap();
    assert_eq!((pixel(&f0, 0, 0), pixel(&f0, 8, 0)), (RED, GREY));
    let f1 = dec.next_frame().unwrap().unwrap();
    assert_eq!(pixel(&f1, 0, 0), RED, "skip keeps frame 0's pixels");
    assert_eq!((pixel(&f1, 8, 0), pixel(&f1, 15, 7)), (RED, RED));
    assert_eq!((pixel(&f1, 0, 8), pixel(&f1, 8, 8)), (GREY, GREY));
}

#[test]
fn subdivided_blocks() {
    let data = movie(&[codebook(), chunk(ID_VQ, 0, &[0x00, 0xF8, 1, 0, 0, 1, 1])]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    let f = dec.next_frame().unwrap().unwrap();
    assert_eq!([pixel(&f, 0, 0), pixel(&f, 1, 1), pixel(&f, 2, 0)], [RED, RED, GREY]);
    assert_eq!([pixel(&f, 0, 2), pixel(&f, 2, 2), pixel(&f, 3, 3)], [GREY, RED, RED]);
    assert_eq!([pixel(&f, 4, 0), pixel(&f, 7, 3)], [RED, RED]);
    assert_eq!([pixel(&f, 0, 4), pixel(&f, 8, 0)], [BLACK, BLACK]);
}

#[test]
fn picture_only_playback_preserves_motion_and_skips_only_that_frames_sound() {
    let first = chunk(ID_VQ, 0, &[0x00, 0xAA, 1, 0, 0, 0]);
    let second = chunk(ID_VQ, 0x0800, &[0x00, 0x10, 0x88]);
    let data = movie(&[codebook(), chunk(ID_SOUND_MONO, 7, &[2]), first, chunk(ID_SOUND_MONO, 9, &[3]), second]);
    let mut reference = RoqDecoder::new(&data).unwrap();
    let mut player = RoqDecoder::new(&data).unwrap();

    assert!(player.advance_frame().unwrap());
    assert_eq!(player.pixels(), reference.next_frame().unwrap().unwrap().rgba);
    let next = player.next_frame().unwrap().unwrap();
    assert_eq!((next.channels, next.audio.as_slice()), (1, [18].as_slice()));
    assert_eq!(next.rgba, reference.next_frame().unwrap().unwrap().rgba);
    assert!(!player.advance_frame().unwrap());
    assert_eq!(player.pixels(), next.rgba);
}

#[test]
fn sound_reads_distinguish_silent_frames_skipped_audio_and_end_of_stream() {
    let picture = || chunk(ID_VQ, 0, &[0, 0]);
    let data = movie(&[
        picture(),
        chunk(ID_SOUND_MONO, 100, &[1, 2]), picture(),
        chunk(ID_SOUND_STEREO, 0, &[3, 4]), picture(),
        picture(),
    ]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    assert_eq!(dec.next_sound().unwrap(), Some((vec![], 0)));
    assert!(dec.advance_frame().unwrap());
    assert_eq!(dec.next_sound().unwrap(), Some((vec![9, 16], 2)));
    assert_eq!(dec.next_sound().unwrap(), Some((vec![], 0)));
    assert_eq!(dec.next_sound().unwrap(), None);
}

#[test]
fn mono_sound() {
    let data = movie(&[
        chunk(ID_SOUND_MONO, 1000, &[0x03, 0x82, 0x7F]),
        chunk(ID_SOUND_MONO, 32000, &[0x7F]),
        chunk(ID_SOUND_MONO, (-100i16).cast_unsigned(), &[0x81]),
        codebook(),
        chunk(ID_VQ, 0, &[0x00, 0x00]),
    ]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    let f = dec.next_frame().unwrap().unwrap();
    assert_eq!(f.channels, 1);
    assert_eq!(f.audio, [1009, 1005, 17134, 32767, -101]);
}

#[test]
fn stereo_sound() {
    let data = movie(&[chunk(ID_SOUND_STEREO, 0x1020, &[0x01, 0x81, 0x02, 0x82]), chunk(ID_VQ, 0, &[0x00, 0x00])]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    let f = dec.next_frame().unwrap().unwrap();
    assert_eq!(f.channels, 2);
    assert_eq!(f.audio, [4097, 8191, 4101, 8187]);
}

#[test]
fn truncated_chunk_reports_offset() {
    let mut data = movie(&[]);
    data.extend_from_slice(&chunk(ID_CODEBOOK, 0x0101, &[0; 10])[..11]);
    let mut dec = RoqDecoder::new(&data).unwrap();
    assert_eq!(dec.next_frame().unwrap_err(), RoqError::Truncated { offset: 32, need: 10 });
}

#[test]
fn bad_headers() {
    assert_eq!(RoqDecoder::new(&[0; 8]).err(), Some(RoqError::BadSignature { id: 0 }));
    let sig = [0x84, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 30, 0];
    assert_eq!(RoqDecoder::new(&sig).err(), Some(RoqError::MissingInfo { offset: 8 }));
}
