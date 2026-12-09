fn main() {
    println!("cargo:rerun-if-env-changed=TODORU_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=TODORU_EMBEDDED_CA_PEM");
    println!("cargo:rerun-if-env-changed=TODORU_EMBEDDED_CA_FILE");
    println!("cargo:rerun-if-env-changed=TODORU_DEFAULT_SERVER_URL");

    let ver = std::env::var("TODORU_BUILD_VERSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "dev".to_string());
    println!("cargo:rustc-env=TODORU_VERSION={ver}");

    let default_server = std::env::var("TODORU_DEFAULT_SERVER_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .unwrap_or_default();
    println!("cargo:rustc-env=TODORU_DEFAULT_SERVER_URL={default_server}");

    let ca_pem = std::env::var("TODORU_EMBEDDED_CA_PEM")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("TODORU_EMBEDDED_CA_FILE")
                .ok()
                .filter(|p| !p.trim().is_empty())
                .and_then(|p| std::fs::read_to_string(p).ok())
        })
        .unwrap_or_default();

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let ca_out = std::path::Path::new(&out_dir).join("embedded_ca.pem");
    std::fs::write(ca_out, ca_pem).expect("write embedded_ca.pem");
}
