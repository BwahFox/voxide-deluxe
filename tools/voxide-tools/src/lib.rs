#![feature(optimize_attribute)]
//! VoXide dev tools. Each module backs one binary under `src/bin`.

use std::path::{Path, PathBuf};

mod kinds;
use kinds::*; // bstate.rs finds the block ids in the crate root
#[allow(missing_docs)]
#[path = "../../../game/src/bstate.rs"]
pub mod bstate;
#[allow(missing_docs)]
#[path = "../../../game/src/edits.rs"]
pub mod edits;
#[allow(missing_docs)]
#[path = "../../../game/src/demo.rs"]
pub mod demo;
pub mod demo_pack;
#[allow(missing_docs)]
#[path = "../../../game/src/cardjob.rs"]
pub mod cardjob;
#[allow(missing_docs)]
#[path = "../../../game/src/cardhead.rs"]
pub mod cardhead;
#[allow(missing_docs)]
#[path = "../../../game/src/layoutfile.rs"]
pub mod layoutfile;
pub mod inflate;
pub mod music;
pub mod pack;
pub mod png;
pub mod profile;
pub mod save;
pub mod sfx;
pub mod tapes;
pub mod texcard;
pub mod tutorial;

/// The repository root (this crate sits in `tools/voxide-tools`).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
