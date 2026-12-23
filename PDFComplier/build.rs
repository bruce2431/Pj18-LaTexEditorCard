use std::{env, fs, path::Path};

fn add(dir: &Path, root: &Path, out: &mut String) {
    println!("cargo:rerun-if-changed={}", dir.display());
    for e in fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() {
            add(&path, root, out);
        } else {
            file(&path, root, out);
        }
    }
}
fn file(path: &Path, root: &Path, out: &mut String) {
    println!("cargo:rerun-if-changed={}", path.display());
    let name = path
        .strip_prefix(root)
        .unwrap()
        .to_str()
        .unwrap()
        .replace('\\', "/");
    let full = Path::new(&env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(path);
    out.push_str(&format!("{name:?}=>Some(include_bytes!({full:?})),\n"));
}
fn main() {
    if let Some(path) = env::var_os("PJ18_WINDOWS_LIB") {
        println!(
            "cargo:rustc-link-search=native={}",
            Path::new(&path).display()
        );
    }
    println!("cargo:rerun-if-env-changed=PJ18_WINDOWS_LIB");
    // Only ship the two browser cards. Backend files and workspace data are never web resources.
    let root = Path::new("../.claude/preview");
    let mut code = "fn embedded(name:&str)->Option<&'static [u8]>{match name {\n".to_owned();
    for card in ["pdf", "log"] {
        for name in ["index.html", "card.json"] {
            file(&root.join(card).join(name), root, &mut code);
        }
        for name in ["js", "css", "lib"] {
            let dir = root.join(card).join(name);
            if dir.is_dir() {
                add(&dir, root, &mut code);
            }
        }
    }
    code.push_str("_=>None}}\n");
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("cards.rs"),
        code,
    )
    .unwrap();
}
