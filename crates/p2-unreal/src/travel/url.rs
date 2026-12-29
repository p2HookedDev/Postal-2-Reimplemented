use std::sync::Arc;

use crate::config::atoi;
use crate::{LoaderRef, Vm};

pub(super) const PLAYER_DEFAULTS: [&str; 7] = ["Name", "Team", "Class", "Skin", "Face", "Voice", "OverrideClass"];
const GAME_OPTION: &str = "Game=";
const LOAD: &str = "load";
const QUIET: &str = "quiet";
const PUSH: &str = "push";
const POP: &str = "pop";
const PEER: &str = "peer";
pub(crate) const RESTART: &str = "restart";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TravelUrl {
    pub map: String,
    pub options: Vec<String>,
    pub portal: String,
}

impl TravelUrl {
    pub fn parse(url: &str) -> Self {
        let url = url.trim_start();
        let split = url.find(['?', '#']).unwrap_or(url.len());
        let mut parsed = Self { map: url[..split].to_owned(), ..Self::default() };
        let mut rest = &url[split..];
        while let Some(kind) = rest.chars().next() {
            let end = rest[1..].find(['?', '#']).map_or(rest.len(), |i| i + 1);
            let part = &rest[1..end];
            if kind == '?' {
                if !part.is_empty() {
                    add_option(&mut parsed.options, part);
                }
            } else {
                part.clone_into(&mut parsed.portal);
            }
            rest = &rest[end..];
        }
        parsed
    }

    pub fn options_text(&self) -> String {
        let mut text = String::with_capacity(self.options_len());
        self.write_options(&mut text);
        text
    }

    fn options_len(&self) -> usize {
        self.options.iter().map(|s| s.len() + 1).sum()
    }

    fn write_options(&self, text: &mut String) {
        for option in &self.options {
            text.push('?');
            text.push_str(option);
        }
    }

    pub fn has_option(&self, key: &str) -> bool {
        self.options.iter().any(|option| option.eq_ignore_ascii_case(key))
    }

    pub(crate) fn loads_save(&self) -> bool {
        self.has_option(LOAD) || self.options.iter().any(|option| option.split_once('=').is_some_and(|(key, _)| key.eq_ignore_ascii_case(LOAD)))
    }

    pub(crate) fn hub_stack_level(&self, left: i32, own: i32) -> i32 {
        if self.loads_save() {
            own
        } else if self.has_option(PUSH) {
            left + 1
        } else if self.has_option(POP) {
            (left - 1).max(0)
        } else if self.has_option(PEER) {
            left
        } else {
            0
        }
    }

    pub fn text(&self) -> String {
        self.text_with_prefix("")
    }

    pub(crate) fn text_with_prefix(&self, prefix: &str) -> String {
        let mut text = String::with_capacity(prefix.len() + self.map.len() + self.options_len() + self.portal.len() + 1);
        text.push_str(prefix);
        text.push_str(&self.map);
        self.write_options(&mut text);
        if !self.portal.is_empty() {
            text.push('#');
            text.push_str(&self.portal);
        }
        text
    }

    pub fn resolve(&self, base: &[String], travel_type: ETravelType) -> Self {
        let mut options: Vec<String> = Vec::new();
        if travel_type == ETravelType::Absolute {
            options.clone_from(&self.options);
            for option in base {
                let Some((key, _)) = option.split_once('=') else { continue };
                if PLAYER_DEFAULTS.iter().any(|name| name.eq_ignore_ascii_case(key))
                    && !options.iter().any(|o| o.split_once('=').is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)))
                {
                    options.push(option.clone());
                }
            }
        } else {
            const DROPPED: [&str; 5] = [PUSH, POP, PEER, LOAD, QUIET];
            options.extend(base.iter().filter(|option| !DROPPED.iter().any(|name| name.eq_ignore_ascii_case(option))).cloned());
            for option in &self.options {
                add_option(&mut options, option);
            }
        }
        Self { map: self.map.clone(), options, portal: self.portal.clone() }
    }
}

pub(super) fn game_option(option: &str) -> Option<&str> {
    option.get(..GAME_OPTION.len()).filter(|key| key.eq_ignore_ascii_case(GAME_OPTION)).map(|_| &option[GAME_OPTION.len()..])
}

pub(crate) fn add_option(options: &mut Vec<String>, option: &str) {
    let key = option.split_once('=').map(|(key, _)| key);
    match options.iter_mut().find(|old| match key {
        Some(key) => old.split_once('=').is_some_and(|(name, _)| name.eq_ignore_ascii_case(key)),
        None => old.eq_ignore_ascii_case(option),
    }) {
        Some(old) => option.clone_into(old),
        None => options.push(option.to_owned()),
    }
}

const URL_SECTION: &str = "URL";
const URL_PROTOCOL: &str = "Protocol";
const URL_HOST: &str = "Host";
const URL_PORT: &str = "Port";
const URL_MAP: &str = "Map";
const URL_PORTAL: &str = "Portal";
const URL_MAP_EXT: &str = "MapExt";
const URL_SAVE_EXT: &str = "SaveExt";
const HOST_START: &str = "//";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UrlParts {
    pub(crate) host: String,
    pub(crate) port: i32,
    pub(crate) map: String,
    pub(crate) portal: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UrlDefaults {
    pub(crate) parts: UrlParts,
    pub(crate) protocol: String,
    pub(crate) extensions: [String; 2],
}

pub(crate) struct LevelAddress {
    pub(crate) host_port: Arc<str>,
    pub(crate) prefix: String,
}

pub(super) fn split_protocol(text: &str) -> Option<(&str, &str)> {
    let (protocol, rest) = text.split_once(':')?;
    (protocol.len() > 1 && !protocol.contains(['.', '?', '#'])).then_some((protocol, rest))
}

impl UrlParts {
    pub(crate) fn parse(url: &str, defaults: &UrlDefaults) -> Self {
        Self::parse_valid(url, defaults).unwrap_or_else(|| defaults.parts.clone())
    }

    fn parse_valid(url: &str, defaults: &UrlDefaults) -> Option<Self> {
        let mut parts = defaults.parts.clone();
        let url = url.trim_start_matches(' ');
        let (text, tail) = url.split_at(url.find(['?', '#']).unwrap_or(url.len()));
        if tail.contains(' ') {
            return None;
        }
        if tail.contains('#') {
            TravelUrl::parse(url).portal.clone_into(&mut parts.portal);
        }
        let mut protocol = defaults.protocol.as_str();
        let mut far = false;
        let rest = if text.chars().count() > 2 && text.chars().nth(1) == Some(':') {
            text.clone_into(&mut parts.map);
            parts.host.clear();
            defaults.parts.portal.clone_into(&mut parts.portal);
            far = true;
            None
        } else {
            let mut text = text;
            if let Some((scheme, after)) = split_protocol(text) {
                protocol = scheme;
                text = after;
            }
            if let Some(after) = text.strip_prefix(HOST_START) {
                text = after;
                parts.host.clear();
                far = true;
            }
            if text.find('.').is_some_and(|dot| dot > 0 && !defaults.extensions.iter().any(|extension| names_extension(&text[dot + 1..], extension))) {
                let (host, after) = text.split_once('/').map_or((text, None), |(host, after)| (host, Some(after)));
                let host = match host.split_once(':') {
                    Some((host, port)) => {
                        parts.port = atoi(port);
                        host
                    }
                    None => host,
                };
                host.clone_into(&mut parts.host);
                parts.map = if protocol.eq_ignore_ascii_case(&defaults.protocol) { defaults.parts.map.clone() } else { String::new() };
                far = true;
                after
            } else {
                Some(text)
            }
        };
        if let Some(mut map) = rest.filter(|rest| !rest.is_empty()) {
            if protocol.eq_ignore_ascii_case(&defaults.protocol) {
                far = true;
                if let Some((before, portal)) = map.split_once('/') {
                    let (portal, extra) = portal.split_once('/').unwrap_or((portal, ""));
                    if !extra.is_empty() {
                        return None;
                    }
                    if !portal.is_empty() {
                        portal.clone_into(&mut parts.portal);
                    }
                    map = before;
                }
            }
            map.clone_into(&mut parts.map);
        }
        let valid = ![protocol, parts.host.as_str(), parts.portal.as_str()].iter().any(|text| text.contains(' '));
        (valid && (far || tail.contains('?'))).then_some(parts)
    }
}

fn names_extension(after_dot: &str, extension: &str) -> bool {
    after_dot.get(..extension.len()).is_some_and(|head| head.eq_ignore_ascii_case(extension))
        && !after_dot[extension.len()..].chars().next().is_some_and(char::is_alphanumeric)
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn parse_level_address(&self, raw: &str) -> LevelAddress {
        let defaults = self.url_defaults();
        let parts = UrlParts::parse(raw, &defaults);
        let protocol = split_protocol(raw.trim_start_matches(' ')).map_or(defaults.protocol.as_str(), |(scheme, _)| scheme);
        let mail = protocol.eq_ignore_ascii_case("mailto");
        let host = !parts.host.eq_ignore_ascii_case(&defaults.parts.host);
        let mut prefix = String::new();
        if !protocol.eq_ignore_ascii_case(&defaults.protocol) {
            prefix.push_str(protocol);
            prefix.push(':');
            if host && !mail {
                prefix.push_str(HOST_START);
            }
        }
        let host_port = format!("{}:{}", parts.host, parts.port);
        if host || parts.port != defaults.parts.port {
            prefix.push_str(if parts.port == defaults.parts.port { &parts.host } else { &host_port });
            if !mail {
                prefix.push('/');
            }
        }
        LevelAddress { host_port: host_port.into(), prefix }
    }

    pub(crate) fn url_defaults(&self) -> UrlDefaults {
        let value = |key: &str| self.config_value(crate::config::ConfigFile::System, URL_SECTION, key).unwrap_or_default();
        UrlDefaults {
            parts: UrlParts { host: value(URL_HOST), port: self.config_value(crate::config::ConfigFile::System, URL_SECTION, URL_PORT).map_or(7777, |s| atoi(&s)), map: value(URL_MAP), portal: value(URL_PORTAL) },
            protocol: value(URL_PROTOCOL),
            extensions: [value(URL_MAP_EXT), value(URL_SAVE_EXT)],
        }
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ETravelType or Self::Relative {
        Absolute = 0,
        Partial = 1,
        Relative = 2,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TravelSource {
    Client(ETravelType),
    Server,
    Verbatim,
}

impl TravelSource {
    pub(crate) fn browse(self, raw: &str, base: &TravelUrl) -> Option<TravelUrl> {
        let kind = match self {
            Self::Client(kind) => kind,
            Self::Server => ETravelType::Relative,
            Self::Verbatim => return None,
        };
        let mut target = TravelUrl::parse(raw).resolve(&base.options, kind);
        if target.has_option(RESTART) && !target.has_option(POP) {
            return Some(base.clone());
        }
        if kind == ETravelType::Relative {
            if target.map.is_empty() {
                target.map.clone_from(&base.map);
            }
            if !raw.contains('#') {
                target.portal.clone_from(&base.portal);
            }
        }
        Some(target)
    }
}

#[cfg(test)]
mod tests {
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
}
