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
