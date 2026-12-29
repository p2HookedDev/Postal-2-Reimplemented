use super::*;

#[test]
fn parse_url_reads_host_port_map_and_portal_or_falls_back_to_the_defaults() {
    let defaults = UrlDefaults {
        parts: UrlParts { host: String::new(), port: 7777, map: "Index.fuk".into(), portal: String::new() },
        protocol: "postal2".into(),
        extensions: ["fuk".into(), "usa".into()],
    };
    let parts = |host: &str, port, map: &str, portal: &str| UrlParts { host: host.into(), port, map: map.into(), portal: portal.into() };
    assert_eq!(UrlParts::parse("unreal://1.2.3.4:7778/suburbs-1/Door?Name=Dude", &defaults), parts("1.2.3.4", 7778, "suburbs-1/Door", ""));
    assert_eq!(UrlParts::parse("1.2.3.4:7778/suburbs-1/Door", &defaults), parts("1.2.3.4", 7778, "suburbs-1", "Door"));
    assert_eq!(UrlParts::parse("server.example.com", &defaults), parts("server.example.com", 7777, "Index.fuk", ""));
    assert_eq!(UrlParts::parse("suburbs-1.fuk#Front", &defaults), parts("", 7777, "suburbs-1.fuk", "Front"));
    assert_eq!(UrlParts::parse("C:\\Maps\\x.fuk", &defaults), parts("", 7777, "C:\\Maps\\x.fuk", ""));
    assert_eq!(UrlParts::parse("map/portal/extra", &defaults), defaults.parts);
    assert_eq!(UrlParts::parse("", &defaults), defaults.parts);
    assert_eq!(UrlParts::parse("host.com?bad option", &defaults), defaults.parts);
}

#[test]
fn travel_keeps_the_level_options() {
    let base = ["Game=GameTypes.GameSinglePlayer", "Mutator=", "Workshop=0", "LOAD", "peer", "Name=Player"].map(String::from);
    let url = TravelUrl::parse("homeatnight#").resolve(&base, ETravelType::Relative);
    assert_eq!(url.text(), "homeatnight?Game=GameTypes.GameSinglePlayer?Mutator=?Workshop=0?Name=Player");
    let url = TravelUrl::parse("suburbs-1#FromHouse?peer?Workshop=1").resolve(&base, ETravelType::Partial);
    assert_eq!(url.options, ["Game=GameTypes.GameSinglePlayer", "Mutator=", "Workshop=1", "Name=Player", "peer"]);
    let url = TravelUrl::parse("startup?Game=Engine.GameInfo").resolve(&base, ETravelType::Absolute);
    assert_eq!(url.options, ["Game=Engine.GameInfo", "Name=Player"]);
}

#[test]
fn game_option_gives_the_class_path_of_a_game_option_only() {
    assert_eq!(game_option("game=GameTypes.AWPGameInfo"), Some("GameTypes.AWPGameInfo"));
    assert_eq!(game_option("Game="), Some(""));
    assert_eq!([game_option("Gam"), game_option("Name=Dude")], [None, None]);
}

#[test]
fn hub_depth_follows_the_travel_options() {
    let depth = |url: &str| TravelUrl::parse(url).hub_stack_level(2, 7);
    assert_eq!([depth("a?load"), depth("a?push"), depth("a?pop"), depth("a?peer"), depth("a")], [7, 3, 1, 2, 0]);
    assert_eq!(TravelUrl::parse("a?pop").hub_stack_level(0, 7), 0);
}

#[test]
fn url_portal_before_options() {
    let url = TravelUrl::parse("suburbs-1#FromHouse?peer?Game=GameTypes.GameSinglePlayer");
    assert_eq!((url.map.as_str(), url.portal.as_str()), ("suburbs-1", "FromHouse"));
    assert_eq!(url.options_text(), "?peer?Game=GameTypes.GameSinglePlayer");
    let url = TravelUrl::parse("intro.fuk?Game=X?Mutator=?Workshop=0#");
    assert_eq!((url.map.as_str(), url.portal.as_str()), ("intro.fuk", ""));
    assert_eq!(url.options, ["Game=X", "Mutator=", "Workshop=0"]);
    assert_eq!(TravelUrl::parse("?Name=Dude#Start").portal, "Start");
}
