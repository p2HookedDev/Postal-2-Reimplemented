use std::path::PathBuf;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::links::{BYTES, byte_array};
use crate::native::{Field, Str};
use crate::native_id::group;
use crate::natives::{bool_arg, given, int_arg, str_arg, text_arg};
use crate::states::Event;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, classes};

pub(crate) const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const PADDING: char = '=';
const SEND_PIECE: usize = 512;
const DEFAULT_EXPIRY_SECONDS: i32 = 86_400;
const HTTP_DATE: &str = "%d %b %Y %H:%M:%S GMT";
const CHARSET: &str = "charset";
const SEPARATORS: [char; 2] = ['/', '\\'];
const TAG_OPEN: &str = "<%";
const TAG_CLOSE: &str = "%>";
const COMMENT_OPEN: &str = "<!--";
const COMMENT_CLOSE: &str = "-->";
const INCLUDE: &str = "#include ";
const INCLUDE_FILE: &str = "file=";
const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];
const QUOTES: [char; 2] = ['"', '\''];

#[derive(Default)]
pub(crate) struct Web {
    variables: FxHashMap<ObjectId, Vec<(String, String)>>,
    replacements: FxHashMap<ObjectId, FxHashMap<String, String>>,
}

impl Web {
    pub(crate) fn forget(&mut self, gone: &FxHashSet<ObjectId>) {
        self.variables.retain(|object, _| !gone.contains(object));
        self.replacements.retain(|object, _| !gone.contains(object));
    }

    fn values(&self, request: ObjectId, name: &str) -> impl Iterator<Item = &str> {
        let name = name.to_uppercase();
        self.variables.get(&request).into_iter().flatten().rev().filter(move |(own, _)| *own == name).map(|(_, value)| value.as_str())
    }

    fn replacement(&self, response: ObjectId, name: &str) -> String {
        self.replacements.get(&response).and_then(|map| map.get(&name.to_lowercase())).cloned().unwrap_or_default()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Piece<'a> {
    Text(&'a str),
    Tag(&'a str),
    Include { file: &'a str, comment: &'a str },
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn web_native(&mut self, native: group::Web, this: ObjectId, args: &mut [Value]) -> Result<Option<Value>, Error> {
        use group::Web as N;
        let value = match native {
            N::AddVariable => {
                self.host.web.variables.entry(this).or_default().push((str_arg(args, 0).to_uppercase(), text_arg(args, 1)));
                return Ok(None);
            }
            N::GetVariable => Value::Str(self.host.web.values(this, str_arg(args, 0)).next().map_or_else(|| text_arg(args, 1), str::to_owned).into()),
            N::GetVariableCount => Value::Int(i32::try_from(self.host.web.values(this, str_arg(args, 0)).count()).unwrap_or(i32::MAX)),
            // Retail reads before the first value for a negative number.
            N::GetVariableNumber => {
                let found = usize::try_from(int_arg(args, 1)).ok().and_then(|number| self.host.web.values(this, str_arg(args, 0)).nth(number));
                Value::Str(found.map_or_else(|| text_arg(args, 2), str::to_owned).into())
            }
            N::DecodeBase64 => Value::Str(decode_base64(str_arg(args, 0)).into()),
            N::Subst => {
                let map = self.host.web.replacements.entry(this).or_default();
                if bool_arg(args, 2) {
                    map.clear();
                }
                map.insert(str_arg(args, 0).to_lowercase(), text_arg(args, 1));
                return Ok(None);
            }
            N::ClearSubst => {
                self.host.web.replacements.remove(&this);
                return Ok(None);
            }
            N::GetHTTPExpiration => {
                let offset = if given(args, 0) { int_arg(args, 0) } else { DEFAULT_EXPIRY_SECONDS };
                Value::Str(http_date(chrono::Utc::now().timestamp() + i64::from(offset)).into())
            }
            N::IncludeUHTM => {
                self.include_template(this, str_arg(args, 0), None)?;
                return Ok(None);
            }
            N::LoadParsedUHTM => {
                let mut parsed = String::new();
                self.include_template(this, str_arg(args, 0), Some(&mut parsed))?;
                Value::Str(parsed.into())
            }
            N::IncludeBinaryFile => {
                self.include_binary(this, str_arg(args, 0))?;
                return Ok(None);
            }
        };
        Ok(Some(value))
    }

    fn include_template(&mut self, response: ObjectId, filename: &str, out: Option<&mut String>) -> Result<(), Error> {
        let (root, name) = filename.rsplit_once(SEPARATORS).unwrap_or(("", filename));
        self.include_text(response, root, name, out, &mut Vec::new()).map(drop)
    }

    /// Unlike retail: includes append to a returned string, an unclosed comment ends it, a self-include stays text.
    fn include_text(&mut self, response: ObjectId, root: &str, name: &str, mut out: Option<&mut String>, open: &mut Vec<PathBuf>) -> Result<bool, Error> {
        let folder = self.response_text(response, classes::WebResponse::IncludePath);
        let path = if name.starts_with(SEPARATORS) { web_path(&folder, name) } else { web_path(&web_path(&folder, root), name) };
        let Some(file) = self.valid_web_file(&folder, &path) else { return Ok(false) };
        if open.contains(&file) {
            return Ok(false);
        }
        let Ok(bytes) = std::fs::read(&file) else {
            self.diagnostics.log.push(format!("WebServer: Unable to open include file {path}"));
            return Ok(false);
        };
        open.push(file);
        let text = crate::util_natives::decode(&bytes);
        let charset = self.response_text(response, classes::WebResponse::CharSet);
        self.host.web.replacements.entry(response).or_default().insert(CHARSET.to_owned(), charset);
        for piece in template_pieces(&text) {
            match piece {
                Piece::Text(text) => self.emit(response, text, &mut out)?,
                Piece::Tag(name) => {
                    let value = self.host.web.replacement(response, name);
                    self.emit(response, &value, &mut out)?;
                }
                Piece::Include { file, comment } => {
                    if !self.include_text(response, root, file, out.as_deref_mut(), open)? {
                        self.emit(response, comment, &mut out)?;
                    }
                }
            }
        }
        open.pop();
        Ok(true)
    }

    fn emit(&mut self, response: ObjectId, text: &str, out: &mut Option<&mut String>) -> Result<(), Error> {
        if let Some(out) = out {
            out.push_str(text);
            return Ok(());
        }
        let chars: Vec<char> = text.chars().collect();
        for piece in chars.chunks(SEND_PIECE) {
            self.event(response, Event::SendText, [Value::Str(piece.iter().collect::<String>().into()), Value::Bool(true)])?;
        }
        Ok(())
    }

    fn include_binary(&mut self, response: ObjectId, filename: &str) -> Result<(), Error> {
        let folder = self.response_text(response, classes::WebResponse::IncludePath);
        let path = web_path(&folder, filename);
        let Some(file) = self.valid_web_file(&folder, &path) else { return Ok(()) };
        let Ok(bytes) = std::fs::read(file) else {
            self.diagnostics.log.push(format!("WebServer: Unable to open include file {path}"));
            return Ok(());
        };
        for piece in bytes.chunks(BYTES) {
            self.event(response, Event::SendBinary, [Value::Int(i32::try_from(piece.len()).unwrap_or(0)), byte_array(piece)])?;
        }
        Ok(())
    }

    /// Retail keeps the first include folder it sees for the whole run; ours reads it at each call.
    fn valid_web_file(&mut self, folder: &str, path: &str) -> Option<PathBuf> {
        let root = Some(folder).filter(|folder| !folder.is_empty()).and_then(|folder| self.resolve_path(folder).canonicalize().ok()).filter(|root| root.is_dir());
        let Some(root) = root else {
            self.diagnostics.log.push(format!("WebServer: Bad IncludePath: {folder}"));
            return None;
        };
        let file = self.resolve_path(path);
        let file_folder = if file.is_dir() { Some(file.as_path()) } else { file.parent() };
        let Some(file_folder) = file_folder.and_then(|at| at.canonicalize().ok()) else {
            self.diagnostics.log.push(format!("WebServer: Invalid Filename: {path}"));
            return None;
        };
        if !file_folder.starts_with(&root) {
            self.diagnostics.log.push(format!("WebServer: Filename not under web root: {} <-> {}", file_folder.display(), root.display()));
            return None;
        }
        Some(file)
    }

    fn response_text(&self, response: ObjectId, field: Field<Str>) -> String {
        match self.store.get(response, field) {
            Some(Value::Str(text)) => text.to_string(),
            _ => String::new(),
        }
    }
}

fn web_path(folder: &str, name: &str) -> String {
    format!("{}/{}", folder.trim_end_matches(SEPARATORS), name.trim_start_matches(SEPARATORS))
}

fn template_pieces(mut rest: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    loop {
        let tag = rest.find(TAG_OPEN);
        let at = match (tag, rest.find(COMMENT_OPEN)) {
            (Some(tag), Some(comment)) => tag.min(comment),
            (Some(at), None) | (None, Some(at)) => at,
            (None, None) => break,
        };
        pieces.push(Piece::Text(&rest[..at]));
        rest = &rest[at..];
        if tag == Some(at) {
            let body = &rest[TAG_OPEN.len()..];
            // A tag with no end loses its '<' and the rest reads on as text.
            let Some(end) = body.find(TAG_CLOSE) else {
                rest = &rest[1..];
                continue;
            };
            pieces.push(Piece::Tag(&body[..end]));
            rest = &body[end + TAG_CLOSE.len()..];
        } else {
            let body = &rest[COMMENT_OPEN.len()..];
            let Some(end) = body.find(COMMENT_CLOSE) else { break };
            let comment = &rest[..COMMENT_OPEN.len() + end + COMMENT_CLOSE.len()];
            pieces.push(include_name(body).map_or(Piece::Text(comment), |file| Piece::Include { file, comment }));
            rest = &rest[comment.len()..];
        }
    }
    pieces.push(Piece::Text(rest));
    pieces.retain(|piece| *piece != Piece::Text(""));
    pieces
}

fn include_name(body: &str) -> Option<&str> {
    let rest = without_prefix(body.trim_start_matches(SPACE), INCLUDE)?;
    let rest = without_prefix(rest.trim_start_matches(SPACE), INCLUDE_FILE)?.trim_start_matches(SPACE);
    let quote = rest.chars().next().filter(|first| QUOTES.contains(first))?;
    let (name, _) = rest[quote.len_utf8()..].split_once(quote)?;
    Some(name).filter(|name| !name.is_empty())
}

fn without_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len()).filter(|head| head.eq_ignore_ascii_case(prefix)).map(|_| &text[prefix.len()..])
}

fn decode_base64(text: &str) -> String {
    let (mut bytes, mut partial) = (Vec::new(), 0u8);
    for (place, ch) in text.chars().enumerate() {
        if ch == PADDING {
            match place % 4 {
                0 | 1 => return String::new(),
                2 => bytes.push(partial),
                _ => {}
            }
            break;
        }
        let Some(value) = BASE64.iter().position(|&letter| char::from(letter) == ch) else { return String::new() };
        let value = value as u8;
        match place % 4 {
            0 => partial = value << 2,
            1 => {
                bytes.push(partial | (value >> 4));
                partial = value << 4;
            }
            2 => {
                bytes.push(partial | (value >> 2));
                partial = value << 6;
            }
            _ => bytes.push(partial | value),
        }
    }
    bytes.iter().take_while(|&&byte| byte != 0).map(|&byte| char::from(byte)).collect()
}

fn http_date(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0).map(|at| at.format(HTTP_DATE).to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::*;

    #[test]
    fn base64_decodes_as_retail_and_refuses_what_retail_refuses() {
        assert_eq!(decode_base64("QWxhZGRpbjpvcGVuIHNlc2FtZQ=="), "Aladdin:open sesame");
        assert_eq!(decode_base64("QQ=="), "A");
        assert_eq!(decode_base64("QUI="), "AB");
        assert_eq!(decode_base64("QUJD"), "ABC");
        assert_eq!(decode_base64("QUJDRA"), "ABCD");
        assert_eq!(decode_base64("QU JD"), "");
        assert_eq!(decode_base64("Q==="), "");
        assert_eq!(decode_base64("QUJD="), "");
        assert_eq!(decode_base64("QUI=ignored"), "AB");
        assert_eq!(decode_base64("AEE="), "");
    }

    #[test]
    fn expiry_dates_read_day_month_year_and_time_in_gmt() {
        assert_eq!(http_date(1_431_648_000), "15 May 2015 00:00:00 GMT");
        assert_eq!(http_date(1_431_648_000 + i64::from(DEFAULT_EXPIRY_SECONDS) + 3_661), "16 May 2015 01:01:01 GMT");
    }

    #[test]
    fn a_template_cuts_into_text_tags_and_includes() {
        let pieces = template_pieces("a<%x%>b<!-- #INCLUDE  file='f.inc' -->c<!-- note -->d<%e<!-- open");
        assert_eq!(pieces, [
            Piece::Text("a"),
            Piece::Tag("x"),
            Piece::Text("b"),
            Piece::Include { file: "f.inc", comment: "<!-- #INCLUDE  file='f.inc' -->" },
            Piece::Text("c"),
            Piece::Text("<!-- note -->"),
            Piece::Text("d"),
            Piece::Text("%e"),
            Piece::Text("<!-- open"),
        ]);
        assert_eq!(include_name(" #include file=\"\" -->"), None);
    }

    #[test]
    fn web_paths_join_with_one_separator() {
        assert_eq!(web_path("../Web/", "/inc/a.uhtm"), "../Web/inc/a.uhtm");
        assert_eq!(web_path(&web_path("../Web", ""), "a.uhtm"), "../Web/a.uhtm");
    }

    #[test]
    fn an_include_of_an_open_template_stays_text_and_a_repeated_include_reads_again() {
        let mut package = PackageBuilder::new("WebFixture");
        let class = package.class("WebResponse", None);
        for name in ["IncludePath", "CharSet"] {
            package.property(class, name, PropertyType::Str, 0);
        }
        let dir = package.write_to_temp("web-includes").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("WebFixture", "WebResponse").unwrap();
        let response = vm.new_object(class, None);
        let web = dir.join("web");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(web.join("a.uhtm"), "a<!-- #include file=\"b.inc\" -->|<!-- #include file=\"b.inc\" -->").unwrap();
        std::fs::write(web.join("b.inc"), "b<!-- #include file=\"a.uhtm\" -->").unwrap();
        vm.store.set(response, classes::WebResponse::IncludePath, Value::Str(web.display().to_string().into()));
        let parsed = vm.web_native(group::Web::LoadParsedUHTM, response, &mut [Value::Str("a.uhtm".into())]).unwrap();
        assert_eq!(parsed, Some(Value::Str("ab<!-- #include file=\"a.uhtm\" -->|b<!-- #include file=\"a.uhtm\" -->".into())));
    }
}
