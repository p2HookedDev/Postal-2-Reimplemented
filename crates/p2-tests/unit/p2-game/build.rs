use super::revision_watch;

#[test]
fn a_packed_branch_watches_its_existing_parent_until_the_loose_ref_appears() {
    let file = std::env::current_exe().unwrap();
    let dir = file.parent().unwrap();
    let missing = dir.join(format!("pending-{}", std::process::id())).join("branch");
    let branch = "refs/heads/topic/branch";
    assert_eq!(revision_watch(branch, &missing), Some(dir));
    assert_eq!(revision_watch(branch, &file), Some(file.as_path()));
    assert_eq!(revision_watch("HEAD", &file), Some(file.as_path()));
    assert_eq!(revision_watch("packed-refs", &file), Some(file.as_path()));
    assert_eq!(revision_watch("packed-refs", &missing), None);
}
