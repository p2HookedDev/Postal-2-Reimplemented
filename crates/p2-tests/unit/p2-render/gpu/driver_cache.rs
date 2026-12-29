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

const LARGE: usize = 2 * COMPARE_CHUNK + 37;

fn cache_path(test: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("p2-pipeline-{test}-{}", std::process::id()));
    assert!(!folder.exists(), "temporary folder already in use");
    folder.join("driver.bin")
}

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at % 251) as u8).collect()
}

#[test]
fn an_unchanged_cache_file_is_not_written_again() {
    let path = cache_path("unchanged");
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    for len in [0, 1, 17, COMPARE_CHUNK - HEADER_SIZE, COMPARE_CHUNK, LARGE] {
        let data = payload(len);
        assert!(write_cache_file(&path, &data).unwrap());
        std::fs::write(&partial, b"untouched").unwrap();
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut protected = writable.clone();
        protected.set_readonly(true);
        std::fs::set_permissions(&path, protected).unwrap();
        let result = write_cache_file(&path, &data);
        std::fs::set_permissions(&path, writable).unwrap();

        let sentinel = std::fs::read(&partial).ok();
        if sentinel.is_some() {
            std::fs::remove_file(&partial).unwrap();
        }
        let current = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        assert_eq!(sentinel.as_deref(), Some(&b"untouched"[..]), "{len} unchanged bytes were written again: {result:?}");
        assert!(!result.unwrap());
        assert!(current == sealed(&data), "{len} bytes");
    }
}

#[test]
fn a_missing_or_different_cache_file_is_replaced() {
    let path = cache_path("replaced");
    for len in [17, LARGE] {
        let data = payload(len);
        let good = sealed(&data);
        let mut other = data.clone();
        other[len - 1] ^= 1;
        let mut stale = vec![
            ("same size, other data", sealed(&other)),
            ("cut short", good[..good.len() - 1].to_vec()),
            ("header only", good[..HEADER_SIZE].to_vec()),
            ("empty", Vec::new()),
            ("extra tail", [&good[..], &[0]].concat()),
        ];
        for at in [0, MAGIC.len(), HEADER_SIZE, good.len() / 2, good.len() - 1] {
            let mut damaged = good.clone();
            damaged[at] ^= 1;
            stale.push(("one damaged byte", damaged));
        }
        assert!(!path.parent().unwrap().exists());
        assert!(write_cache_file(&path, &data).unwrap());
        assert!(std::fs::read(&path).unwrap() == good, "{len} bytes into a missing folder");
        for (case, bytes) in stale {
            std::fs::write(&path, bytes).unwrap();
            assert!(write_cache_file(&path, &data).unwrap());
            assert!(std::fs::read(&path).unwrap() == good, "{case}, {len} bytes");
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }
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
