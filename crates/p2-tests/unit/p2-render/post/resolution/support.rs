pub(crate) fn test_device_limit(app: &mut App, limit: u32) {
    let support = Support::default();
    support.0.ready_limit.store(limit, Ordering::Release);
    app.insert_resource(support);
}
