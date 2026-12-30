//! Worlds as files: `worlds/07 CASTLETN/world.voxs`. The number is the slot, the
//! rest of the folder's name is for people. A save is written beside the old one
//! and takes its place; the one before it stays as `world.voxs.bak`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const FILE: &str = "world.voxs";
const BAK: &str = "world.voxs.bak";
const TMP: &str = "world.voxs.tmp";

/// The folder of `slot`, if there is a save in it.
fn find(root: &Path, slot: u8) -> Option<PathBuf> {
    let number = format!("{:02}", slot as u32 + 1);
    let mut found: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix(&number).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
        .map(|e| e.path())
        .filter(|p| p.join(FILE).is_file() || p.join(BAK).is_file())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// The slot of the world whose folder has this name.
pub fn named(root: &Path, name: &str) -> Option<u8> {
    (0..99).find(|&s| {
        let dir = find(root, s);
        dir.is_some_and(|d| d.file_name().is_some_and(|f| f.to_string_lossy()[2..].trim() == safe_name(name)))
    })
}

pub fn exists(root: &Path, slot: u8) -> bool {
    find(root, slot).is_some()
}

/// The save of `slot`: the newest whole one.
pub fn read(root: &Path, slot: u8) -> Option<Vec<u8>> {
    let dir = find(root, slot)?;
    fs::read(dir.join(FILE)).or_else(|_| fs::read(dir.join(BAK))).ok()
}

fn put(dir: &Path, data: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut f = fs::File::create(dir.join(TMP))?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    if dir.join(FILE).is_file() {
        fs::rename(dir.join(FILE), dir.join(BAK))?;
    }
    fs::rename(dir.join(TMP), dir.join(FILE))
}

pub fn safe_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || " -_!".contains(c) { c } else { '_' })
        .collect()
}

pub fn write(root: &Path, slot: u8, name: &str, data: &[u8]) -> bool {
    let name = safe_name(name);
    let want = root.join(format!("{:02} {}", slot as u32 + 1, name).trim_end());
    let dir = find(root, slot).unwrap_or_else(|| want.clone());
    if let Err(e) = put(&dir, data) {
        eprintln!("voxide: could not save {}: {e}", dir.display());
        return false;
    }
    // A renamed world's folder follows it; if it cannot, the save is good anyway.
    if dir != want && !want.exists() {
        let _ = fs::rename(&dir, &want);
    }
    true
}

/// Delete a world: the files made here, and the folder if nothing else is in it.
pub fn delete(root: &Path, slot: u8) -> bool {
    let Some(dir) = find(root, slot) else {
        return false;
    };
    for f in [TMP, BAK, FILE] {
        let _ = fs::remove_file(dir.join(f));
    }
    let gone = !dir.join(FILE).exists() && !dir.join(BAK).exists();
    let _ = fs::remove_dir(&dir);
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worlds_keep_their_folder_name_and_last_whole_save() {
        let root = std::env::temp_dir().join(format!("voxide-worlds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(!exists(&root, 0) && read(&root, 0).is_none() && !delete(&root, 0));
        assert!(write(&root, 0, "CASTLETN", b"one"));
        assert!(write(&root, 9, "A/B..", b"ten"));
        assert!(root.join("01 CASTLETN").join(FILE).is_file());
        assert!(root.join("10 A_B__").is_dir());
        assert!(!exists(&root, 1));
        assert!(write(&root, 0, "CASTLETN", b"two"));
        assert_eq!(read(&root, 0).unwrap(), b"two");
        assert_eq!(fs::read(root.join("01 CASTLETN").join(BAK)).unwrap(), b"one");
        // Killed between the two renames: the save before is found.
        fs::remove_file(root.join("01 CASTLETN").join(FILE)).unwrap();
        assert_eq!(read(&root, 0).unwrap(), b"one");
        // A rename takes the folder along.
        assert!(write(&root, 0, "CITY    ", b"three"));
        assert!(root.join("01 CITY").is_dir() && !root.join("01 CASTLETN").exists());
        assert_eq!(read(&root, 0).unwrap(), b"three");
        // Somebody's own file in there outlives the world.
        fs::write(root.join("01 CITY").join("notes.txt"), b"mine").unwrap();
        assert!(delete(&root, 0) && !exists(&root, 0));
        assert!(root.join("01 CITY").join("notes.txt").is_file());
        assert!(delete(&root, 9) && !root.join("10 A_B__").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
