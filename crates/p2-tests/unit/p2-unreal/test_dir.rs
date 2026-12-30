pub(crate) use p2_test_package::TestDir;

#[test]
fn repeated_fixture_names_keep_writes_and_cleanup_separate() {
    let name = "fixture-isolation";
    let first = TestDir::new(name);
    let file = "saved.ini";
    std::fs::write(first.join(file), "old data").unwrap();
    let second = TestDir::new(name);
    assert!(!second.join(file).exists());
    let path = second.to_path_buf();
    drop(second);
    assert!(!path.exists());
    assert_eq!(std::fs::read_to_string(first.join(file)).unwrap(), "old data");
}
