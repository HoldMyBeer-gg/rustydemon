//! A model as one web page: the viewer, three.js and the `.glb` in a
//! single `.html` that opens from disk with a double-click.
//!
//! A browser will not let a page opened from a file fetch the files
//! beside it, so nothing is beside it. The three.js modules and the model
//! sit in the page as base64, and the page's own first script hands them
//! to the browser as in-memory modules. The vendored three.js bytes are
//! embedded as they are.

/// The page, with `<!--RD:PAYLOAD-->` where the embedded files go.
const TEMPLATE: &str = include_str!("../../../assets/webviewer/viewer.html");
const ICON: &[u8] = include_bytes!("../../../assets/webviewer/icon.png");

/// The three.js modules, each under the name the page's import map gives
/// it. The `rd:` names stand in for the relative imports between them.
pub(super) const MODULES: [(&str, &str); 5] = [
    (
        "rd:core",
        include_str!("../../../assets/webviewer/vendor/three/build/three.core.js"),
    ),
    (
        "three",
        include_str!("../../../assets/webviewer/vendor/three/build/three.module.js"),
    ),
    (
        "rd:bgu",
        include_str!(
            "../../../assets/webviewer/vendor/three/examples/jsm/utils/BufferGeometryUtils.js"
        ),
    ),
    (
        "rd:skel",
        include_str!("../../../assets/webviewer/vendor/three/examples/jsm/utils/SkeletonUtils.js"),
    ),
    (
        "three/addons/loaders/GLTFLoader.js",
        include_str!("../../../assets/webviewer/vendor/three/examples/jsm/loaders/GLTFLoader.js"),
    ),
];

/// The page that shows `glb`.
pub fn page(glb: &[u8]) -> String {
    // Everything embedded is base64, whose letters cannot close an
    // element or start one, so nothing in a model can act as markup.
    let mut payload = String::new();
    for (name, source) in MODULES {
        payload.push_str("<script type=\"text/plain\" class=\"rd-mod\" data-name=\"");
        payload.push_str(name);
        payload.push_str("\">");
        payload.push_str(&base64(source.as_bytes()));
        payload.push_str("</script>\n");
    }
    payload.push_str("<script type=\"text/plain\" id=\"rd-glb\">");
    payload.push_str(&base64(glb));
    payload.push_str("</script>");
    TEMPLATE
        .replacen("RD_ICON_BASE64", &base64(ICON), 1)
        .replacen("<!--RD:PAYLOAD-->", &payload, 1)
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64, padded.
pub(super) fn base64(bytes: &[u8]) -> String {
    let letter = |six: u32| {
        let at = usize::try_from(six & 63).unwrap_or(0);
        char::from(ALPHABET.get(at).copied().unwrap_or(b'A'))
    };
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        out.push(letter(n >> 18));
        out.push(letter(n >> 12));
        out.push(if chunk.len() > 1 { letter(n >> 6) } else { '=' });
        out.push(if chunk.len() > 2 { letter(n) } else { '=' });
    }
    out
}

/// The "Export As web page" beside an export that builds a `.glb`: the
/// same model, wrapped in the page.
pub fn action(glb: &super::ExportAction) -> super::ExportAction {
    let build = std::sync::Arc::clone(&glb.build);
    super::ExportAction {
        label: "Export As web page",
        default_extension: "html",
        filter_name: "Web page",
        build: std::sync::Arc::new(move |raw, path| {
            build(raw, path).map(|glb| page(&glb).into_bytes())
        }),
    }
}

/// Adds the web page export after the last export, when that one builds
/// a `.glb`.
pub fn offer(exports: &mut Vec<super::ExportAction>) {
    if let Some(last) = exports.last() {
        if last.default_extension == "glb" {
            let page = action(last);
            exports.push(page);
        }
    }
}
