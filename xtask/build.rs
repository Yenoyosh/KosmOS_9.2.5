fn main() {
    // Rebuild xtask whenever the shared release identity changes.
    println!("cargo:rerun-if-changed=../kernel/src/version.rs");
}
