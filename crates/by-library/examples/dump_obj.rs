//! Dev helper: writes library meshes as OBJ files for visual inspection.
//!
//! `cargo run -p by-library --example dump_obj -- <out-dir> [id-prefix...]`
//! Without prefixes a representative selection is written.

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args
        .next()
        .expect("usage: dump_obj <out-dir> [id-prefix...]");
    let mut prefixes: Vec<String> = args.collect();
    if prefixes.is_empty() {
        prefixes = [
            "truss/f34/2000",
            "truss/f33/2000",
            "truss/f32/2000",
            "truss/f34/corner-2way-90",
            "truss/f34/cube-6way",
            "truss/f34/arc-r3000-90",
            "truss/ground/f34/",
            "stage/deck/2000x1000/1000",
            "stage/stairs/1000/1000",
            "stage/railing/2000",
            "stage/riser/",
            "rigging/",
            "video/led/500/8x4",
            "video/screen/4000x2250",
            "atmosphere/",
            "props/",
        ]
        .map(String::from)
        .to_vec();
    }
    std::fs::create_dir_all(&out).expect("create out dir");
    let catalog = by_library::Catalog::builtin();
    for item in catalog.items() {
        if !prefixes.iter().any(|p| item.id.starts_with(p.as_str())) {
            continue;
        }
        let mesh = item.mesh();
        let file = format!("{out}/{}.obj", item.id.replace('/', "_"));
        std::fs::write(&file, mesh.to_obj()).expect("write obj");
        println!("{file}: {} triangles", mesh.triangle_count());
    }
}
