use std::collections::hash_map::Entry;
use std::fmt::Write as _;

use rustc_hash::FxHashMap;

use crate::caseless::{Caseless, Text};

#[derive(Debug, Clone, Default)]
pub struct Ini {
    sections: FxHashMap<Caseless, Vec<(String, String)>>,
    order: Vec<Caseless>,
}

impl Ini {
    /// Retail's reader: lines split at CR or LF and never trimmed, a header only when `[` and `]` are the line's ends,
    /// a key line split at its first `=`, one pair of surrounding quotes dropped from a value, nothing read past a NUL.
    pub fn parse(text: &str) -> Self {
        let mut ini = Self::default();
        let mut current: Option<&str> = None;
        let text = text.split_once('\0').map_or(text, |(text, _)| text);
        for line in text.split(['\r', '\n']).filter(|line| !line.is_empty()) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                ini.entries_mut(name);
                current = Some(name);
            } else if let (Some(section), Some((key, value))) = (current, line.split_once('='))
                && let Some(entries) = ini.sections.get_mut(&section as &dyn Text)
            {
                let value = match value.strip_prefix('"') {
                    Some(inner) if value.ends_with('"') => inner.strip_suffix('"').unwrap_or(inner),
                    _ => value,
                };
                entries.push((key.to_owned(), value.to_owned()));
            }
        }
        ini
    }

    fn entries_mut(&mut self, section: &str) -> &mut Vec<(String, String)> {
        match self.sections.entry(Caseless(section.into())) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                self.order.push(entry.key().clone());
                entry.insert(Vec::new())
            }
        }
    }

    pub fn read(path: impl AsRef<std::path::Path>) -> std::io::Result<Self> {
        Ok(Self::from_bytes(&std::fs::read(path)?))
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section).iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::parse(&file_text(bytes))
    }

    pub fn get_all<'a>(&'a self, section: &str, key: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let key = key.to_owned();
        self.section(section).iter().filter(move |(k, _)| k.eq_ignore_ascii_case(&key)).map(|(_, v)| v.as_str())
    }

    pub fn section(&self, section: &str) -> &[(String, String)] {
        self.sections.get(&section as &dyn Text).map_or(&[], Vec::as_slice)
    }

    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(|name| &*name.0)
    }

    pub fn has_section(&self, section: &str) -> bool {
        self.sections.contains_key(&section as &dyn Text)
    }

    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let entries = self.entries_mut(section);
        let mut seen = false;
        entries.retain_mut(|(k, v)| {
            if !k.eq_ignore_ascii_case(key) {
                return true;
            }
            value.clone_into(v);
            !std::mem::replace(&mut seen, true)
        });
        if !seen {
            entries.push((key.to_owned(), value.to_owned()));
        }
    }

    pub fn set_all(&mut self, section: &str, key: &str, values: &[String]) {
        let entries = self.entries_mut(section);
        let at = entries.iter().position(|(k, _)| k.eq_ignore_ascii_case(key)).unwrap_or(entries.len());
        entries.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
        let at = at.min(entries.len());
        entries.splice(at..at, values.iter().map(|value| (key.to_owned(), value.clone())));
    }

    pub fn retain_sections(&mut self, mut keep: impl FnMut(&str) -> bool) {
        let sections = &mut self.sections;
        self.order.retain(|name| {
            let kept = keep(&name.0);
            if !kept {
                sections.remove(name);
            }
            kept
        });
    }

    pub fn retain_keys(&mut self, keep: impl Fn(&str, &str) -> bool) {
        for (name, entries) in &mut self.sections {
            entries.retain(|(key, _)| keep(&name.0, key));
        }
    }

    pub fn overlay(&mut self, top: Self) {
        let Self { mut sections, order } = top;
        for name in order {
            if let Some(entries) = sections.remove(&name) {
                *self.entries_mut(&name.0) = entries;
            }
        }
    }

    pub fn overlay_keys(&mut self, top: &Self, keep: impl Fn(&str, bool) -> bool) {
        for name in &top.order {
            let Some(entries) = top.sections.get(name).filter(|_| keep(&name.0, self.sections.contains_key(name))) else { continue };
            let mut keys: Vec<&str> = Vec::new();
            for (key, _) in entries {
                if !keys.iter().any(|seen| seen.eq_ignore_ascii_case(key)) {
                    keys.push(key);
                }
            }
            for key in keys {
                let values: Vec<String> = entries.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, value)| value.clone()).collect();
                self.set_all(&name.0, key, &values);
            }
        }
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for name in &self.order {
            let _ = writeln!(text, "[{}]", name.0);
            for (key, value) in &self.sections[name] {
                let _ = writeln!(text, "{key}={value}");
            }
            text.push('\n');
        }
        text
    }
}

/// A file's text as retail reads it: UTF-16 after a byte order mark when the size is even, else one char per byte.
pub fn file_text(bytes: &[u8]) -> String {
    let units = |rest: &[u8], unit: fn([u8; 2]) -> u16| String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|&pair| unit(pair)).collect::<Vec<_>>());
    match bytes {
        [0xFF, 0xFE, rest @ ..] if bytes.len().is_multiple_of(2) => units(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] if bytes.len().is_multiple_of(2) => units(rest, u16::from_be_bytes),
        _ => bytes.iter().map(|&byte| char::from(byte)).collect(),
    }
}

/// Text as retail writes a file: one byte per char, or little-endian UTF-16 after a byte order mark when a char needs it.
pub fn file_bytes(text: &str) -> Vec<u8> {
    text.chars().map(u8::try_from).collect::<Result<_, _>>().unwrap_or_else(|_| [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect())
}

pub fn ini_truthy(text: &str) -> bool {
    text.eq_ignore_ascii_case("true") || text == "1"
}

/// The C runtime's `atoi`: an optional sign and the digits after it, wrapping past 32 bits (unverified).
pub fn atoi(text: &str) -> i32 {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let value = digits.bytes().take_while(u8::is_ascii_digit).fold(0_i32, |total, digit| total.wrapping_mul(10).wrapping_add(i32::from(digit - b'0')));
    if negative { value.wrapping_neg() } else { value }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-package/ini.rs"]
mod tests;
