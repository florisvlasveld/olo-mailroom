//! Mailroom is built with the kit of one Olo release, and they differ. What
//! only a newer one has is looked up in its source.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(olo_names_the_gpu, olo_reduces_motion)");
    let kit = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../../crates/interface/src/platform.rs");
    println!("cargo::rerun-if-changed={}", kit.display());
    let kit = std::fs::read_to_string(&kit).unwrap_or_default();
    // (From v2026.12.25 on.)
    if kit.contains("pub struct ExternalLayouts") {
        println!("cargo::rustc-cfg=olo_names_the_gpu");
    }
    // (From v2026.12.29 on.)
    if kit.contains("pub fn reduce_motion()") {
        println!("cargo::rustc-cfg=olo_reduces_motion");
    }
}
