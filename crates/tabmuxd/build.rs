//! Puts the built phone page (`dist/`, from `npm run build:phone`) into the program.
use std::fmt::Write;
use std::path::Path;

const MISSING: &str = "The phone page is missing from this build of tabmuxd. \
    Run `npm run build:phone` and build it again.";

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
    let out = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut files = Vec::new();
    collect(&dist, &mut files);
    files.sort();
    if files.is_empty() {
        // Tests do not need the page, but nobody should get a program without it.
        assert!(std::env::var("PROFILE").unwrap() != "release", "{MISSING}");
        let page = Path::new(&out).join("index.html");
        std::fs::write(&page, format!("<!doctype html><p>{MISSING}")).unwrap();
        files.push(("/index.html".into(), page.display().to_string()));
    }
    let mut code = String::from("static FILES: &[(&str, &[u8])] = &[\n");
    for (name, path) in files {
        writeln!(code, "    ({name:?}, include_bytes!({path:?})),").unwrap();
    }
    code.push_str("];\n");
    std::fs::write(Path::new(&out).join("page.rs"), code).unwrap();
}

fn collect(dir: &Path, files: &mut Vec<(String, String)>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            let name = path.strip_prefix(&root).unwrap().display().to_string();
            files.push((format!("/{name}"), path.display().to_string()));
        }
    }
}
