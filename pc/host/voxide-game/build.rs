//! The version on the title screen, as the PS1 build writes it.

include!("../../../game/version.rs");

fn main() {
    let here = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = here.ancestors().nth(3).expect("crate must live at <repo>/pc/host/voxide-game");
    emit_version(repo, &std::env::var("CARGO_PKG_VERSION").unwrap());
}
