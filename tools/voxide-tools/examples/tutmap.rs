//! Print every block of the tutorial world as x,y,z,kind,block, to draw plans from.

use voxide_tools::{bstate, edits::Edits, tutorial};
fn main() {
    let b = tutorial::payload();
    let (c, f) = (b[493] as usize, b[494] as usize);
    let mut e = Box::new(Edits::new());
    e.read_packed(&b[497 + c * 116 + f * 18..], |b| b).expect("read");
    eprintln!("payload {} B, {} records", b.len(), e.len());
    e.for_each(|_, x, y, z, b| println!("{x},{y},{z},{},{}", bstate::kind_of(b), b));
}
