#[path = "/home/emily/.build/voxide-deluxe/game/src/fastlz.rs"]
mod fastlz;
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let data = std::fs::read(&path).unwrap();
    // The edit section is what compresses; take the whole file for a fair test.
    for (name, src) in [("whole file", &data[..])] {
        let mut out = vec![0u8; fastlz::bound(src.len())];
        let mut t = fastlz::Tables::new();
        let t0 = Instant::now();
        let n = fastlz::compress(src, &mut out, &mut t).unwrap();
        let e = t0.elapsed();
        println!("{name}: {} -> {n} B ({:.1}%), host {:?}", src.len(), 100.0*n as f64/src.len() as f64, e);
        let mut back = vec![0u8; src.len()];
        let mut i = 0usize;
        let got = psx_mc::compress::decompress_from(|| { if i==n {None} else {i+=1; Some(out[i-1])} }, &mut back);
        println!("  round trip: {:?} identical {}", got, back == src);
    }
}
