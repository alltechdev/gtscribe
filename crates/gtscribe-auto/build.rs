//! Pack the sorted word lists in `data/` for the binary: front coding (each
//! word stores how many leading bytes it shares with the one before, then
//! the rest), with a full word every `RESTART` words so that a lookup can
//! binary-search the restart points and decode at most one block. About
//! half the size of the plain lists, and nothing to unpack at run time.

use std::fmt::Write as _;
use std::path::Path;

const RESTART: usize = 32;

fn pack(name: &str, words: &str) -> String {
    let words: Vec<&str> = words.lines().filter(|w| !w.is_empty()).collect();
    for w in words.windows(2) {
        assert!(w[0] < w[1], "{name}: not sorted or repeated at {:?}", w);
    }
    for w in &words {
        assert!(
            w.len() < 256 && w.bytes().all(|b| b.is_ascii_graphic()),
            "{name}: unusual word {w:?}"
        );
    }
    let (mut data, mut restarts) = (Vec::<u8>::new(), Vec::<u32>::new());
    let mut prev: &[u8] = b"";
    for (i, w) in words.iter().enumerate() {
        let w = w.as_bytes();
        let shared = if i % RESTART == 0 {
            restarts.push(data.len() as u32);
            0
        } else {
            w.iter()
                .zip(prev)
                .take_while(|(a, b)| a == b)
                .count()
                .min(255)
        };
        data.push(shared as u8);
        data.push((w.len() - shared) as u8);
        data.extend_from_slice(&w[shared..]);
        prev = w;
    }
    let out_dir = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out_dir).join(format!("{name}.bin")), &data).unwrap();
    let mut out = String::new();
    writeln!(
        out,
        "pub(crate) static {name}: crate::Packed = crate::Packed {{ count: {}, restart: {RESTART}, data: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}.bin\")), restarts: &{restarts:?} }};",
        words.len()
    )
    .unwrap();
    out
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let mut out = String::new();
    for (name, file) in [
        ("LOWER_CASE_WORDS", "lower-case-words.txt"),
        ("UPPER_CASE_WORDS", "upper-case-words.txt"),
    ] {
        let path = dir.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        out.push_str(&pack(
            name,
            &std::fs::read_to_string(&path).expect("read word list"),
        ));
    }
    std::fs::write(
        Path::new(&std::env::var("OUT_DIR").unwrap()).join("case_words.rs"),
        out,
    )
    .unwrap();
}
