//! The single-file web page export.

use super::web_page::{action, base64, offer, page, MODULES};
use super::ExportAction;
use std::sync::Arc;

/// Plain base64 decoding, for reading a page back.
fn unbase64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("not base64: {other}"),
    };
    let mut out = Vec::new();
    for quad in text.as_bytes().chunks(4) {
        assert_eq!(quad.len(), 4, "base64 comes in fours");
        let data: Vec<u8> = quad.iter().copied().filter(|&c| c != b'=').collect();
        let mut n = 0u32;
        for &c in &data {
            n = (n << 6) | u32::from(value(c));
        }
        n <<= 6 * (4 - data.len() as u32);
        let bytes = n.to_be_bytes();
        out.extend_from_slice(&bytes[1..data.len()]);
    }
    out
}

/// The text inside the first element that opens with `open`.
fn block<'a>(html: &'a str, open: &str) -> &'a str {
    let from = html.find(open).unwrap_or_else(|| panic!("no {open}")) + open.len();
    let len = html[from..].find("</script>").expect("an end");
    &html[from..from + len]
}

#[test]
fn base64_matches_the_standard_vectors() {
    // RFC 4648, section 10.
    for (plain, coded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
    }
    assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
}

#[test]
fn base64_round_trips_every_byte_at_every_length() {
    let all: Vec<u8> = (0..=255).collect();
    for len in [0, 1, 2, 3, 4, 5, 254, 255, 256] {
        assert_eq!(unbase64(&base64(&all[..len])), &all[..len], "{len}");
    }
}

#[test]
fn the_page_carries_the_model_byte_for_byte() {
    // Bytes that would break out of a script element if written raw.
    let glb = b"glTF</script><script>alert(1)</script>\0\xff\xfe--></body>".to_vec();
    let html = page(&glb);
    let held = block(&html, "<script type=\"text/plain\" id=\"rd-glb\">");
    assert_eq!(unbase64(held), glb);
    assert!(!html.contains("alert(1)"), "the model is never written raw");
}

#[test]
fn the_page_carries_every_three_module_unchanged() {
    let html = page(b"glTF");
    for (name, source) in MODULES {
        let open = format!("<script type=\"text/plain\" class=\"rd-mod\" data-name=\"{name}\">");
        assert_eq!(unbase64(block(&html, &open)), source.as_bytes(), "{name}");
    }
    assert_eq!(html.matches("class=\"rd-mod\"").count(), MODULES.len());
}

#[test]
fn the_page_needs_nothing_beside_it() {
    let html = page(b"glTF");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.trim_end().ends_with("</html>"));
    // Nothing is left to fill in, and nothing points outside the file.
    for absent in [
        "RD:PAYLOAD",
        "RD_ICON",
        "model.glb",
        "icon.png",
        "vendor/",
        " src=",
        "http://",
        "https://",
    ] {
        // The three.js sources mention URLs in comments, but they are
        // base64 here, so any hit is in the page itself.
        assert!(!html.contains(absent), "{absent} is in the page");
    }
    assert!(
        html.contains("<link rel=\"icon\" type=\"image/png\" href=\"data:image/png;base64,iVBOR")
    );
}

#[test]
fn the_embedded_files_come_before_the_script_that_reads_them() {
    let html = page(b"glTF");
    let at = |what: &str| html.find(what).unwrap_or_else(|| panic!("no {what}"));
    assert!(at("id=\"rd-glb\"") < at("id=\"rd-boot\""));
    assert!(at("class=\"rd-mod\"") < at("id=\"rd-boot\""));
    // The import map is made by the boot script, so the page's module
    // must come after it.
    assert!(at("id=\"rd-boot\"") < at("<script type=\"module\">"));
}

#[test]
fn every_relative_import_between_the_modules_has_a_name_in_the_page() {
    // The modules are loaded from memory, where "./" and "../" lead
    // nowhere. The boot script renames each one; a three.js update that
    // adds another must fail here, not in a browser.
    let html = page(b"glTF");
    let boot = block(&html, "<script id=\"rd-boot\">");
    let mut found = 0;
    for (name, source) in MODULES {
        for (at, _) in source.match_indices("from '.") {
            let rest = &source[at + 5..];
            let end = rest[1..].find('\'').expect("a closing quote") + 2;
            let specifier = &rest[..end];
            assert!(
                boot.contains(&format!("[\"{specifier}\", ")),
                "{name} imports {specifier}, which the page does not rename"
            );
            found += 1;
        }
    }
    assert!(found >= 3, "the check found the imports it is there for");
    // And each stand-in name is a module the page carries.
    for stand_in in ["'rd:core'", "'rd:bgu'", "'rd:skel'"] {
        assert!(boot.contains(stand_in), "{stand_in}");
        let name = stand_in.trim_matches('\'');
        assert!(MODULES.iter().any(|(n, _)| *n == name), "{name}");
    }
}

#[test]
fn an_empty_model_still_makes_a_page() {
    let html = page(&[]);
    assert_eq!(
        block(&html, "<script type=\"text/plain\" id=\"rd-glb\">"),
        ""
    );
    assert!(html.contains("id=\"rd-boot\""));
}

#[test]
fn the_page_can_say_a_recording_will_not_be_clear() {
    // Safari and Firefox film black where Chrome leaves the background
    // out, so the page asks the browser and renames the tick box. The
    // asking needs a browser; this holds the words and the parts in place.
    let html = page(b"glTF");
    assert!(html.contains("<span id=\"seqcleartext\">Clear background</span>"));
    assert!(html.contains("'Black background'"));
    assert!(html.contains("async function recordingKeepsClear()"));
    // It films with the type the real recording uses, or it answers for
    // a different recorder. The function ends at the first line that is
    // only a brace; lines() does not care how the checkout ends them.
    let check = &html[html
        .find("async function recordingKeepsClear()")
        .expect("the check")..];
    let body: Vec<&str> = check.lines().take_while(|line| *line != "}").collect();
    assert!(body.len() < check.lines().count(), "the check has an end");
    assert!(body.iter().any(|line| line.contains("mimeType: videoType")));
}

fn glb_action(result: Result<Vec<u8>, String>) -> ExportAction {
    ExportAction {
        label: "Export As glTF (rigged)",
        default_extension: "glb",
        filter_name: "glTF binary",
        build: Arc::new(move |_raw, _path| result.clone()),
    }
}

#[test]
fn the_web_page_export_wraps_the_glb_one() {
    let web = action(&glb_action(Ok(b"glTF-bytes".to_vec())));
    assert_eq!(web.label, "Export As web page");
    assert_eq!(web.default_extension, "html");
    assert_eq!(web.filter_name, "Web page");
    let html = (web.build)(b"raw", std::path::Path::new("out.html")).expect("a page");
    let html = String::from_utf8(html).expect("utf-8");
    let held = block(&html, "<script type=\"text/plain\" id=\"rd-glb\">");
    assert_eq!(unbase64(held), b"glTF-bytes");
}

#[test]
fn a_failed_glb_export_fails_the_web_page_too() {
    let web = action(&glb_action(Err("no mesh".into())));
    let err = (web.build)(b"raw", std::path::Path::new("out.html")).unwrap_err();
    assert_eq!(err, "no mesh");
}

#[test]
fn a_glb_export_is_offered_as_a_web_page_too() {
    let mut exports = vec![glb_action(Ok(b"glTF".to_vec()))];
    offer(&mut exports);
    let labels: Vec<_> = exports.iter().map(|e| e.label).collect();
    assert_eq!(labels, ["Export As glTF (rigged)", "Export As web page"]);
}

#[test]
fn only_a_glb_export_gets_a_web_page() {
    // Nothing to wrap.
    let mut none = Vec::new();
    offer(&mut none);
    assert!(none.is_empty());
    // The last export is not a model a browser can show.
    let mut obj = vec![ExportAction {
        label: "Export As OBJ",
        default_extension: "obj",
        filter_name: "Wavefront OBJ",
        build: Arc::new(|_raw, _path| Ok(Vec::new())),
    }];
    offer(&mut obj);
    assert_eq!(obj.len(), 1);
    // Asking twice does not offer it twice.
    let mut twice = vec![glb_action(Ok(b"glTF".to_vec()))];
    offer(&mut twice);
    offer(&mut twice);
    assert_eq!(twice.len(), 2);
}
