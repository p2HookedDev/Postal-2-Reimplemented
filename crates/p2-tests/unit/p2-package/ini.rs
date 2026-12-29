use super::*;

#[test]
fn lines_read_as_retail_reads_them() {
    let ini = Ini::parse(
        "top=ignored\r[Engine.GameInfo]\r\nGoreLevel=0\n;RenderDevice=x\n  [Indented]\nKey = 1\n Lead=2\nTrail=3 \n\
             Quoted=\"a b\"\nHalf=\"a\nLone=\"\nbroken line\n[engine.gameinfo]\nPaths=a\nPaths=b\nGoreLevel=1\n[Empty]\n\0[After]\nx=1\n",
    );
    assert_eq!(
        ini.to_text(),
        "[Engine.GameInfo]\nGoreLevel=0\n;RenderDevice=x\nKey = 1\n Lead=2\nTrail=3 \nQuoted=a b\nHalf=\"a\nLone=\n\
             Paths=a\nPaths=b\nGoreLevel=1\n\n[Empty]\n\n"
    );
    assert_eq!(ini.get("ENGINE.GAMEINFO", "gorelevel"), Some("1"));
    assert_eq!(ini.get_all("Engine.GameInfo", "Paths").collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!((ini.get("Engine.GameInfo", "Key"), ini.get("Engine.GameInfo", "Lead")), (None, None));
    assert_eq!(ini.get("Nope", "Paths"), None);
}

#[test]
fn overlaid_keys_replace_only_their_own_lines_in_the_sections_kept() {
    let mut base = Ini::parse("[A]
Keep=1
List=x
List=y
[B]
One=1
");
    base.overlay_keys(&Ini::parse("[a]
list=z
New=2
[B]
One=9
[C]
Three=3
"), |section, held| held && !section.eq_ignore_ascii_case("B"));
    assert_eq!(base.to_text(), "[A]
Keep=1
list=z
New=2

[B]
One=1

");
}

#[test]
fn written_text_reads_back_unchanged() {
    let mut ini = Ini::default();
    for (key, value) in [("Key ", " spaced "), (";Note", "x"), ("Empty", ""), ("Struct", "(A=\"b\",C=1)")] {
        ini.set("Section", key, value);
    }
    ini.set("Other", "x", "\u{E9}\u{263A}");
    let again = Ini::from_bytes(&file_bytes(&ini.to_text()));
    assert_eq!(again.to_text(), ini.to_text());
    assert_eq!(again.get("Section", "Key "), Some(" spaced "));
}

#[test]
fn set_replaces_and_round_trips() {
    let mut ini = Ini::parse("[A]\nx=1\ny=2\nx=3\n");
    ini.set("a", "X", "9");
    ini.set("B", "z", "True");
    assert_eq!(ini.get_all("A", "x").collect::<Vec<_>>(), ["9"]);
    let again = Ini::parse(&ini.to_text());
    assert_eq!((again.get("A", "y"), again.get("b", "Z")), (Some("2"), Some("True")));
}

#[test]
fn save_keeps_section_spelling_order_and_other_lines() {
    let text = "[URL]\nProtocol=unreal\nPort=7777\n\n[Engine.Engine]\nRenderDevice=D3DDrv.D3DRenderDevice\nAudioDevice=ALAudio.ALAudioSubsystem\n\n\
                    [Core.System]\nPaths=../System/*.u\nPaths=../Maps/*.fuk\n\n";
    let mut ini = Ini::parse(text);
    ini.set("engine.engine", "renderdevice", "Other");
    let saved = text.replace("D3DDrv.D3DRenderDevice", "Other");
    assert_eq!(ini.to_text(), saved);
    ini.set("CORE.SYSTEM", "Suppress", "DevLoad");
    ini.set("New", "a", "1");
    assert_eq!(ini.to_text(), format!("{}\nSuppress=DevLoad\n\n[New]\na=1\n\n", saved.trim_end()));
}

#[test]
fn set_all_replaces_a_repeated_key_in_place() {
    let mut ini = Ini::parse("[A]\nx=1\ny=2\nx=3\n");
    ini.set_all("A", "X", &["a".to_owned(), "b".to_owned(), "c".to_owned()]);
    let keys: Vec<String> = ini.section("A").iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert_eq!(keys, ["X=a", "X=b", "X=c", "y=2"]);
    ini.set_all("B", "z", &["1".to_owned()]);
    assert_eq!(ini.get_all("b", "Z").collect::<Vec<_>>(), ["1"]);
    ini.set_all("A", "x", &[]);
    assert_eq!(ini.get("A", "x"), None);
}

#[test]
fn sections_split_apart_and_overlay_back() {
    let mut ini = Ini::parse("[A]\nx=1\n[B]\ny=2\n");
    let mut shared = ini.clone();
    shared.retain_sections(|section| section.eq_ignore_ascii_case("a"));
    ini.retain_sections(|section| !section.eq_ignore_ascii_case("a"));
    assert_eq!((shared.get("A", "x"), shared.get("B", "y"), ini.get("A", "x")), (Some("1"), None, None));
    ini.set("B", "z", "3");
    ini.overlay(Ini::parse("[a]\nx=4\n[b]\ny=5\n"));
    assert_eq!(ini.to_text(), "[B]\ny=5\n\n[a]\nx=4\n\n");
}

#[test]
fn from_bytes_decodes_as_retail() {
    let text = "[A]\r\nx=\u{427}\u{443}\r\n";
    let utf16 = |mark: [u8; 2], unit: fn(u16) -> [u8; 2]| -> Vec<u8> { mark.into_iter().chain(text.encode_utf16().flat_map(unit)).collect() };
    for bytes in [utf16([0xFF, 0xFE], u16::to_le_bytes), utf16([0xFE, 0xFF], u16::to_be_bytes)] {
        assert_eq!(Ini::from_bytes(&bytes).get("A", "x"), Some("\u{427}\u{443}"));
    }
    assert_eq!(Ini::from_bytes(b"[A]\r\nx=\xE9\r\n").get("A", "x"), Some("\u{E9}"));
    assert_eq!(Ini::from_bytes(&[[0xEF, 0xBB, 0xBF].as_slice(), b"[A]\nx=1\n"].concat()).get("A", "x"), None);
    assert_eq!(Ini::from_bytes(&[]).get("A", "x"), None);
}

#[test]
fn file_text_and_bytes_follow_retail() {
    assert_eq!(file_text(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
    assert_eq!(file_text(&[0xFE, 0xFF, 0]), "\u{FE}\u{FF}\0");
    assert_eq!(file_text(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    assert_eq!(file_text(&[0xFF, 0xFE, b'h']), "\u{FF}\u{FE}h");
    assert_eq!(file_text(&[b'a', 0xE9]), "a\u{E9}");
    assert_eq!(file_bytes("a\u{E9}"), [b'a', 0xE9]);
    assert_eq!(file_bytes("\u{263A}"), [0xFF, 0xFE, 0x3A, 0x26]);
    assert_eq!(file_text(&file_bytes("x\u{263A}")), "x\u{263A}");
}
