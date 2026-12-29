//! Write the tutorial world the game carries (`src/tutorial.rs`).

fn main() {
    let path = voxide_tools::repo_root().join("assets/worlds/TUTORIAL.VXS");
    let made = voxide_tools::tutorial::payload();
    std::fs::write(&path, &made).expect("write TUTORIAL.VXS");
    println!("make-tutorial: wrote {} B", made.len());
}
