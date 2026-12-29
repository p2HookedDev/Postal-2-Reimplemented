use super::*;

#[test]
fn decodes_new_and_shared_wedges() {
    let (u, v) = (0.25f32.to_bits(), 0.5f32.to_bits());
    let stream = [
        0x9000_0000 | (0xC000 << 12) | 12,
        (0x4000 << 12) | 6,
        u,
        v,
        0x0FFF_F000,
        v,
        u,
        0xF000_0000,
        u,
        u,
        0xFFFF_FFFF,
    ];
    let (wedges, influences, starts) = decode_stream(&stream).unwrap();
    let points: Vec<u32> = wedges.iter().map(|w| w.point).collect();
    assert_eq!(points, [0, 1, 0]);
    assert_eq!(wedges[1].uv, [0.5, 0.25]);
    assert_eq!(starts, [0, 2, 3]);
    assert_eq!(influences.iter().map(|i| i.bone).collect::<Vec<_>>(), [2, 1, 0]);
    assert!((influences[0].weight - 0.75).abs() < 1e-4);
    assert!((influences[0].weight + influences[1].weight - 1.0).abs() < 1e-6);
    assert_eq!(influences[2], Influence { bone: 0, weight: 1.0 });
    assert!(decode_stream(&stream[..stream.len() - 1]).is_none());
    assert!(decode_stream(&[0xF000_0006, u, v, 0xFFFF_FFFF]).is_none());
    assert!(decode_stream(&[0x0000_0005, u, v, 0xFFFF_FFFF]).is_none());
}
