fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    voxide_native::server::run(&args);
}
