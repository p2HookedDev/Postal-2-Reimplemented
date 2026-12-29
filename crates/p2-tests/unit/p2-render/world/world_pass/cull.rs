use super::{ZoneTest, buffers::view_capacity, changed_records, dirty_runs, recull};

#[test]
fn one_eye_through_sixteen_portals_and_mirrors_respects_device_limits() {
    let fit = |views| view_capacity(views, 40_000, 32, 128 << 20, 256 << 20);
    assert_eq!(fit(0), 0);
    assert_eq!(fit(1), 1);
    assert_eq!(fit(10), 16);
    assert_eq!(fit(17), 32);
    assert_eq!(view_capacity(17, 40_000, 32, 10 * 800_000, 256 << 20), 10);
    assert_eq!(view_capacity(17, 40_000, 32, 128 << 20, 799_999), 0);
    assert_eq!(view_capacity(17, 1, 1, 128 << 20, 3 * 256), 3);
    assert_eq!(view_capacity(1, 0, 0, 128 << 20, 256 << 20), 0);
}

#[test]
fn unchanged_views_only_follow_the_portal_planes_they_read() {
    let mut previous = [0; 512];
    previous[256] = 3;
    let mut view = [0; 256];
    assert!(!recull(ZoneTest::ViewVolumes, false, &previous, 0, &view));
    assert!(recull(ZoneTest::ViewVolumes, true, &previous, 0, &view));
    assert!(recull(ZoneTest::Reached, false, &previous, 256, &view));
    view[0] = 3;
    assert!(!recull(ZoneTest::Reached, true, &previous, 256, &view));
    assert!(recull(ZoneTest::Reached, false, &previous, 512, &view));
    view[140] = 1;
    assert!(recull(ZoneTest::Reached, false, &previous, 256, &view));
}

#[test]
fn clearing_changed_views_preserves_all_unchanged_counts() {
    for mask in 0..256 {
        let slots: [bool; 8] = std::array::from_fn(|i| (mask & (1 << i)) != 0);
        let mut cleared = [0; 8];
        let mut previous = None;
        for run in dirty_runs(&slots) {
            assert!(previous.is_none_or(|end| end < run.start));
            previous = Some(run.end);
            for slot in run {
                cleared[slot] += 1;
            }
        }
        assert_eq!(cleared, slots.map(i32::from));
    }
}

#[test]
#[ignore = "CPU upload preparation probe"]
fn cull_upload_probe() {
    use std::{hint::black_box, time::Instant};
    let sets = vec![[1u32, 2, 3, 4]; 512];
    let mut previous = bytemuck::cast_slice::<_, u8>(&sets).to_vec();
    previous[2048] ^= 1;
    let start = Instant::now();
    for _ in 0..10_000 {
        let mut bytes = Vec::with_capacity(sets.len() * 16);
        for set in black_box(&sets) {
            super::push_u32s(&mut bytes, set);
        }
        black_box(bytes);
    }
    let old = start.elapsed();
    let start = Instant::now();
    for _ in 0..10_000 {
        let range = changed_records(black_box(&previous), bytemuck::cast_slice(black_box(&sets)));
        assert_eq!(range, 2048..2064);
    }
    eprintln!("10k cull preparations, 512 zone records, one edit: {old:?} -> {:?}, 8192 -> 16 bytes", start.elapsed());
}

#[test]
fn upload_covers_every_changed_record_and_replaced_buffer() {
    let old = [0; 128];
    for mask in 0..256 {
        let mut new = old;
        for i in 0..8 {
            new[i * 16 + 7] = ((mask >> i) & 1) as u8;
        }
        let span = changed_records(&old, &new);
        let mut result = old;
        result[span.clone()].copy_from_slice(&new[span.clone()]);
        assert_eq!(result, new);
        assert_eq!(span.is_empty(), mask == 0);
    }
    assert_eq!(changed_records(&[], &old), 0..128);
    assert_eq!(changed_records(&old, &old[..64]), 0..64);
    assert_eq!(changed_records(&old, &[]), 0..0);
}
