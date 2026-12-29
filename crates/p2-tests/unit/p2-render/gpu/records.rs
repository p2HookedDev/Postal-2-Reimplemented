use super::*;

#[test]
fn deferred_upload_keeps_every_change_and_resends_on_replacement() {
    let mut mirror = Mirror::default();
    let mut data = [1; 16 * 5];
    mirror.update(&data);
    assert_eq!(mirror.take(false), 0..80);
    mirror.update(&data);
    assert!(mirror.take(false).is_empty());
    data[19] = 4;
    mirror.update(&data);
    data[60] = 3;
    mirror.update(&data);
    mirror.update(&data);
    assert_eq!(mirror.take(false), 16..64);
    assert_eq!(mirror.bytes, data);
    assert_eq!(mirror.take(true), 0..80);
    mirror.update(&data[..16]);
    assert_eq!(mirror.take(false), 0..16);
    mirror.update(&data);
    mirror.update(&[]);
    assert!(mirror.take(false).is_empty());
    mirror.update(&data);
    assert_eq!(mirror.take(false), 0..80);
}
