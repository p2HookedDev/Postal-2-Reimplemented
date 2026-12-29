use super::*;

#[test]
fn unpacks_signed_fields() {
    let word = 0x7FFu32 | (0x400 << 11) | (0x1FF << 22);
    assert_eq!(unpack_vert(word), [-1.0, -1024.0, 511.0]);
    assert_eq!(unpack_vert(5 | (3 << 11) | (0x3FF << 22)), [5.0, 3.0, -1.0]);
}

#[test]
fn reads_two_frames_and_resolves_face_materials() {
    let mut b = vec![0u8; 25 + 16];
    let int = |b: &mut Vec<u8>, v: i32| b.extend(v.to_le_bytes());
    int(&mut b, 2);
    int(&mut b, 2);
    b.push(4);
    for word in [1u32, 2 << 11, 3 << 22, 0x7FF] {
        b.extend(word.to_le_bytes());
    }
    b.extend([2, 0, 3]);
    for v in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
        b.extend(v.to_le_bytes());
    }
    b.extend([0u8; 12]);
    b.push(0);
    b.push(1);
    b.extend([0, 0, 1, 0, 1, 0, 0, 0]);
    b.push(0);
    b.push(2);
    for (vertex, u, v) in [(0u16, 0.25f32, 0.5f32), (1, 0.75, 1.0)] {
        b.extend(vertex.to_le_bytes());
        b.extend(u.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b.push(1);
    int(&mut b, 0);
    int(&mut b, 1);
    b.extend([0u8; 24]);
    b.push(0);
    int(&mut b, 0);
    b.extend([0, 0, 0, 0]);
    int(&mut b, 2);
    int(&mut b, 2);
    b.extend([0, 0]);

    let mesh = read_body(&mut Reader::new(&b), |_| unreachable!()).unwrap();
    assert_eq!((mesh.frame_verts, mesh.frames), (2, 2));
    assert_eq!(mesh.frame(0), [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0]]);
    assert_eq!(mesh.frame(1), [[0.0, 0.0, 3.0], [-1.0, 0.0, 0.0]]);
    assert!(mesh.frame(2).is_empty());
    assert_eq!(mesh.materials, [0, 3]);
    assert_eq!(mesh.faces, [VertFace { wedges: [0, 1, 1], material: 1 }]);
    assert_eq!(mesh.wedges[1], VertWedge { vertex: 1, uv: [0.75, 1.0] });
    assert!(read_body(&mut Reader::new(&b[..b.len() - 1]), |_| unreachable!()).is_err());
}
