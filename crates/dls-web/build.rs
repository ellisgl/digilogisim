//! Lists the example circuits and the files they read, for the editor in
//! the browser to build in: `$OUT_DIR/examples.rs`, each as
//! `/examples/...` and its bytes. A plugin's examples need their plugin,
//! so they are left out.

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if !path.ends_with("plugins") {
                walk(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

fn main() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").canonicalize().unwrap();
    println!("cargo::rerun-if-changed={}", examples.display());
    let mut files = Vec::new();
    walk(&examples, &mut files);
    let mut code = String::from("/// The example circuits and the files they read: (path, contents).\n");
    code += "pub static EXAMPLES: &[(&str, &[u8])] = &[\n";
    for file in &files {
        println!("cargo::rerun-if-changed={}", file.display());
        let relative = file.strip_prefix(&examples).unwrap();
        let name: Vec<String> =
            relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        writeln!(
            code,
            "    ({:?}, include_bytes!({:?})),",
            format!("/examples/{}", name.join("/")),
            file.display().to_string()
        )
        .unwrap();
    }
    code += "];\n";
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("examples.rs");
    std::fs::write(out, code).unwrap();
}
