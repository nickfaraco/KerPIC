//! Make sure `web/dist/index.html` exists, so the UI can be embedded even when the
//! Svelte app has not been built (no Node.js needed to build kerpic).

use std::fs;
use std::path::PathBuf;

const PLACEHOLDER: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>kerpic</title></head>
<body style="font-family: system-ui, sans-serif; max-width: 40rem; margin: 4rem auto; padding: 0 1rem">
<h1>kerpic</h1>
<p>The web UI has not been built. Run <code>npm install && npm run build</code> in <code>web/</code>,
then rebuild kerpic. The API is available under <code>/api</code>.</p>
</body>
</html>
"#;

fn main() {
    let dist = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../web/dist");
    if !dist.join("index.html").exists() {
        fs::create_dir_all(&dist).expect("create web/dist");
        fs::write(dist.join("index.html"), PLACEHOLDER).expect("write placeholder index.html");
    }
    println!("cargo:rerun-if-changed=../../web/dist");
}
