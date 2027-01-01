//! Put a classic Minecraft texture pack on a memory card image, for CARD
//! TEXTURES in the game's options.
//!
//! Usage: `make-texture-card <pack folder, zip or minecraft.jar> <card.mcd>`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, card] = &args[..] else {
        eprintln!("usage: make-texture-card <pack folder, zip or minecraft.jar> <card.mcd>");
        std::process::exit(2);
    };
    match voxide_tools::texcard::run(from.as_ref(), card.as_ref()) {
        Ok(said) => println!("{said}"),
        Err(e) => {
            eprintln!("make-texture-card: {e}");
            std::process::exit(1);
        }
    }
}
