use super::*;

#[test]
fn sparse_links_keep_insertion_order_without_reserving_every_gap() {
    let mut order = RadiusOrder::default();
    for i in 1..=25 {
        order.relink(ObjectId(i * 257));
    }
    let pages = order.pages.iter().flatten().count();
    let bytes = order.pages.capacity() * size_of::<Option<Box<Page>>>() + pages * size_of::<Page>();
    for i in 1..=25 {
        assert_eq!(order.link(ObjectId(i * 257)).order, u64::from(i));
    }
    assert!(bytes < 32 * 1024, "sparse links reserve {bytes} bytes");
}

#[test]
fn hash_indices_round_half_up_and_clamp_at_world_edges() {
    assert_eq!(indices(Vector::new(-128.0, 127.0, 128.0)), [1024, 1024, 1025]);
    assert_eq!(indices(Vector::new(-129.0, -300_000.0, 5_000_000.0)), [1023, 0, 16_383]);
}
