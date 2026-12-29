fn sealed(data: &[u8]) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(checksum(data).to_le_bytes());
    bytes.extend(data);
    bytes
}
