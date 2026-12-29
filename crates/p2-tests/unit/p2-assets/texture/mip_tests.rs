use super::*;

fn push_mip(file: &mut Vec<u8>, data: &[u8], size: [i32; 2]) {
    let end = (file.len() + 5 + data.len()) as u32;
    file.extend(end.to_le_bytes());
    file.push(data.len() as u8);
    file.extend(data);
    file.extend(size.into_iter().flat_map(i32::to_le_bytes));
    file.extend([0; 2]);
}

#[test]
fn a_mip_borrows_its_bytes_from_the_file() {
    let mut file = Vec::new();
    push_mip(&mut file, &[1, 2, 3, 4], [4, 1]);
    push_mip(&mut file, &[], [2, 1]);
    let mut r = Reader::new(&file);
    let first = read_mip(&mut r).unwrap();
    assert!(std::ptr::eq(first.data, &file[5..9]));
    assert_eq!([first.width, first.height], [4, 1]);
    let empty = read_mip(&mut r).unwrap();
    assert!(empty.data.is_empty());
    assert_eq!([empty.width, empty.height], [2, 1]);
    assert!(r.at_end());
}

#[test]
fn a_malformed_mip_names_its_fault_and_offset() {
    let mut file = Vec::new();
    push_mip(&mut file, &[1, 2, 3, 4], [4, 1]);
    let fault = |file: &[u8]| read_mip(&mut Reader::new(file)).map(|_| ()).unwrap_err().to_string();
    let patched = |at: usize, value: i32| {
        let mut file = file.clone();
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        fault(&file)
    };
    assert_eq!(patched(0, 0), "invalid lazy array skip offset at offset 0x0");
    assert_eq!(patched(9, -1), "invalid mip size at offset 0x9");
    assert_eq!(patched(13, -1), "invalid mip size at offset 0xd");
    assert_eq!(fault(&file[..18]), "unexpected end of data at offset 0x11 (needed 2 bytes)");
}
