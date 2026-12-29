use super::*;

#[test]
fn each_install_and_each_game_inside_one_has_its_own_folder() {
    let data = Path::new("UserData");
    let postal = Path::new("Steam").join("POSTAL2Complete");
    assert_eq!(game_folder_of(data, &postal, &postal.join("System")), data.join("POSTAL2Complete"));
    let paradise = postal.join("Paradise Lost").join("System");
    assert_eq!(game_folder_of(data, &postal, &paradise), data.join("POSTAL2Complete").join("Paradise Lost"));
}
