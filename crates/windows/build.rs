use embed_manifest::{embed_manifest, manifest::DpiAwareness, new_manifest};
fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(new_manifest("Caveman.Windows").dpi_awareness(DpiAwareness::System))
            .expect("embed Windows common-controls manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
