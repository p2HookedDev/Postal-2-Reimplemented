use super::*;

#[test]
fn one_worker_saves_same_frame_completions_and_retries_failed_writes() {
    let mut writes = CacheWrites::default();
    let now = Instant::now();
    assert!(!writes.due(now, 0, false));
    assert!(writes.due(now, 5, false));
    writes.dirty = false;
    let (send, receive) = std::sync::mpsc::channel();
    writes.worker = Some(std::thread::spawn(move || {
        receive.recv().unwrap();
        Err(io::Error::other("synthetic write failure"))
    }));
    let later = now + SAVE_GAP;
    assert!(!writes.due(later, 6, false));
    assert!(writes.dirty);
    send.send(()).unwrap();
    writes.dirty = false;
    writes.finish();
    assert!(writes.dirty);
    assert!(writes.due(later, 6, false));
    writes.dirty = false;
    assert!(!writes.due(later, 7, false));
    assert!(!writes.due(later + SAVE_GAP, 7, true));
    assert!(writes.due(later + SAVE_GAP, 7, false));
}

#[test]
fn cache_file_can_be_replaced_without_leaving_an_old_tail() {
    let path = std::env::temp_dir().join(format!("p2-pipeline-test-{}.bin", std::process::id()));
    write_cache_file(&path, &[2; 700]).unwrap();
    write_cache_file(&path, &[4; 17]).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), sealed(&[4; 17]));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn only_intact_framed_bytes_come_back() {
    let data: Vec<u8> = (0..=255).cycle().take(4000).collect();
    let bytes = sealed(&data);
    assert_eq!(unsealed(&bytes), Some(&data[..]));
    let mut flipped = bytes.clone();
    flipped[bytes.len() / 2] ^= 0x10;
    for damaged in [flipped, bytes[..bytes.len() - 3].to_vec(), bytes[..10].to_vec(), Vec::new(), data] {
        assert_eq!(unsealed(&damaged), None);
    }
}
