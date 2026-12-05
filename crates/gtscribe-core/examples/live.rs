use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).expect("pcm path");
    let paced = std::env::args().nth(2).as_deref() == Some("--paced");
    let t = Instant::now();
    let r = gtscribe_core::recognize(
        std::fs::File::open(path).unwrap(),
        paced,
        &gtscribe_core::Options::default(),
        |p| eprintln!("[{:6.2}s] partial: {p}", t.elapsed().as_secs_f32()),
    );
    println!("[{:6.2}s] {r:?}", t.elapsed().as_secs_f32());
}
