fn main() {
    println!("cargo:rerun-if-env-changed=TODORU_BUILD_VERSION");
    let ver = std::env::var("TODORU_BUILD_VERSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "dev".to_string());
    println!("cargo:rustc-env=TODORU_VERSION={ver}");
}
