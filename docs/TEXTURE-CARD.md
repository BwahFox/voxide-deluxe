# Texture packs from a memory card

`OPTIONS > CARD TEXTURES` reads a texture pack from the memory card in slot 1 and
puts it on in place of the built-in pictures. It is read once: the card can be
swapped for the one with the worlds afterwards. Pressing it again goes back to the
built-in textures. After changing between one player and splitscreen on the
console the pack is read again, so the card has to be in for that.

The game ships no pack. This makes a card from one you have:

    cd tools/voxide-tools
    cargo run --release --bin make-texture-card -- PACK CARD.mcd

`PACK` is a folder, a zip or a `minecraft.jar` with the classic layout
(`terrain.png`, `gui/items.png`, `mob/*.png`, `misc/grasscolor.png`). `CARD.mcd` is
a 128 KiB card image; it is made if there is none, and saves already on it stay. A
pack takes two or three blocks.

Pictures become 16x16 with 16 colours. What the pack has no picture for (modern
blocks, the potions) keeps the built-in one. Do not commit or distribute a card made
from textures that are not yours.

The file's layout is at the top of `game/src/texpack.rs`; what goes where is `MAP` in
`tools/voxide-tools/src/texcard.rs`.
