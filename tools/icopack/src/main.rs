//! Two tools in one. `pack <out.ico> <png>...` writes the icon;
//! `dump <in.ico>` reads one back and writes a PNG per entry.
use std::{fs::File, io::BufReader, path::Path};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args[0].as_str() {
        "pack" => {
            let out = &args[1];
            let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
            for path in &args[2..] {
                let image = ico::IconImage::read_png(BufReader::new(File::open(Path::new(path)).unwrap())).unwrap();
                println!("  {path}: {}x{}", image.width(), image.height());
                dir.add_entry(ico::IconDirEntry::encode(&image).unwrap());
            }
            dir.write(File::create(out).unwrap()).expect("write");
            println!("wrote {out} with {} sizes", args.len() - 2);
        }
        "dump" => {
            let dir = ico::IconDir::read(BufReader::new(File::open(&args[1]).unwrap())).unwrap();
            for (i, e) in dir.entries().iter().enumerate() {
                let img = e.decode().unwrap();
                let out = format!("target/icon/entry-{i}-{}.png", img.width());
                img.write_png(File::create(&out).unwrap()).unwrap();
                println!("  entry {i}: {}x{} -> {out}", e.width(), e.height());
            }
        }
        _ => panic!("pack <out.ico> <png>... | dump <in.ico>"),
    }
}
