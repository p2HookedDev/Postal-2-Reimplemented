use super::{Type, lay_out};

#[test]
fn bools_share_a_dword_and_bytes_pack() {
    let types = [Type::Byte, Type::Bool, Type::Bool, Type::Byte, Type::Byte, Type::Float, Type::Bool];
    let (placed, end) = lay_out(types.iter().map(|t| (t, 1)), 0x28);
    let places: Vec<(u32, u32)> = placed.iter().map(|p| (p.offset, p.mask)).collect();
    assert_eq!(places, [(0x28, 0), (0x2c, 1), (0x2c, 2), (0x30, 0), (0x31, 0), (0x34, 0), (0x38, 1)]);
    assert_eq!(end, 0x3c);
}
