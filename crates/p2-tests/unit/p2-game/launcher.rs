use super::*;

#[test]
fn saved_install_comes_first_then_the_first_found() {
    let found = [PathBuf::from("C:/A"), PathBuf::from("C:/B")];
    assert_eq!(default_install(Some(PathBuf::from("C:/Saved")), &found), Some(PathBuf::from("C:/Saved")));
    assert_eq!(default_install(None, &found), Some(PathBuf::from("C:/A")));
    assert_eq!(default_install(None, &[]), None);
}
