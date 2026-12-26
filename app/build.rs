//! Mailroom is built with the kit of one Olo release, and they differ. What
//! only a newer one has is looked up in its source.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(olo_names_the_gpu)");
    let kit = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../../crates/interface/src/platform.rs");
    println!("cargo::rerun-if-changed={}", kit.display());
    // (From v2026.12.25 on.)
    if std::fs::read_to_string(&kit).is_ok_and(|s| s.contains("pub struct ExternalLayouts")) {
        println!("cargo::rustc-cfg=olo_names_the_gpu");
    }
}
