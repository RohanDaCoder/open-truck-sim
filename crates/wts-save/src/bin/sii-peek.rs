//! Decodes saves, checks the BSII round trip, and prints a structure/unit census.
fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    for f in files {
        let b = std::fs::read(&f).unwrap();
        let d = match wts_save::container::decode(&b) {
            Ok(d) => d,
            Err(e) => {
                println!("{f}: {e}");
                continue;
            }
        };
        print!("{f}: {:?} ", d.encoding);
        if d.bytes.starts_with(b"BSII") {
            let t = std::time::Instant::now();
            match wts_save::bsii::Document::parse(&d.bytes) {
                Ok(doc) => {
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    let same = doc.to_bytes() == d.bytes;
                    println!(
                        "v{} structs {} units {} trailer {} parse {ms:.1} ms round-trip {}",
                        doc.version,
                        doc.structs().count(),
                        doc.units().count(),
                        doc.trailer.len(),
                        if same { "EXACT" } else { "DIFFERS" }
                    );
                }
                Err(e) => println!("parse error: {e}"),
            }
        } else {
            println!("text {} bytes", d.bytes.len());
        }
    }
}
