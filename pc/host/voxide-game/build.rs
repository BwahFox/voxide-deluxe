//! The version on the title screen, as the PS1 build writes it.

include!("../../../game/version.rs");

fn main() {
    let here = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = here.ancestors().nth(3).expect("crate must live at <repo>/pc/host/voxide-game");
    // The repository's own number: this crate's was once left behind, and 1.6.1
    // said V1.5.3 on its title screen.
    let file = repo.join("VERSION");
    println!("cargo:rerun-if-changed={}", file.display());
    let version = std::fs::read_to_string(&file).expect("VERSION");
    let version = version.trim();
    assert_eq!(version, std::env::var("CARGO_PKG_VERSION").unwrap(), "VERSION and pc/host/*/Cargo.toml differ");
    emit_version(repo, version);
}
