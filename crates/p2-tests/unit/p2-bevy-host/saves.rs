use super::load_slot;

#[test]
fn load_urls() {
    assert_eq!(load_slot("?load=21"), Some(21));
    assert_eq!(load_slot("?Game=GameTypes.AWPGameInfo?LOAD=3"), Some(3));
    assert_eq!(load_slot("Suburbs-3?peer#Telepad"), None);
    assert_eq!(load_slot("?load=x"), None);
}
