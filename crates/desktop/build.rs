use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};
use serde_json::Value;
use std::io::Cursor;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // 0. Generate Slint Design Tokens & 16x16 technical dot-grid tiles from SSOT
    let tokens_json_path = repo_root.join("design").join("theme-tokens.json");
    println!("cargo:rerun-if-changed={}", tokens_json_path.display());
    let generated_slint = generate_slint_tokens(&tokens_json_path);
    let generated_slint_path = out_dir.join("generated_tokens.slint");
    std::fs::write(&generated_slint_path, generated_slint)
        .expect("failed to write generated_tokens.slint");

    write_dot_grid_tile(&out_dir.join("dot_grid_dark.png"), [255, 255, 255, 20]);
    write_dot_grid_tile(&out_dir.join("dot_grid_light.png"), [27, 28, 30, 24]);

    let slint_cfg =
        slint_build::CompilerConfiguration::new().with_include_paths(vec![out_dir.clone()]);
    slint_build::compile_with_config("ui/app.slint", slint_cfg)
        .expect("failed to compile Slint UI");

    let icon_png_path = repo_root.join("assets").join("todoru-icon.png");
    println!("cargo:rerun-if-changed={}", icon_png_path.display());
    let img = image::open(&icon_png_path).unwrap_or_else(|e| {
        panic!("failed to load icon {}: {e}", icon_png_path.display())
    });

    // 1. Export crisp 32x32 raw RGBA bytes for the system tray icon (zero runtime decoding overhead)
    let tray = img.resize_exact(32, 32, FilterType::Lanczos3).to_rgba8();
    std::fs::write(out_dir.join("tray_icon.rgba"), tray.as_raw())
        .expect("failed to write tray_icon.rgba");

    // 2. Build universal multi-resolution Windows ICO (16/24/32/48/64 BMP+mask + 256 PNG)
    let ico_bytes = build_multi_res_ico(&img);
    let out_ico = out_dir.join("todoru.ico");
    std::fs::write(&out_ico, &ico_bytes).expect("failed to write OUT_DIR/todoru.ico");

    // Also copy to workspace target/todoru.ico so NSIS installer uses the exact same icon
    let target_ico = repo_root.join("target").join("todoru.ico");
    let _ = std::fs::create_dir_all(target_ico.parent().unwrap());
    let _ = std::fs::write(&target_ico, &ico_bytes);

    // 3. Embed Windows PE icon + version metadata into todoru-desktop.exe
    #[cfg(target_os = "windows")]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon(out_ico.to_str().expect("utf8 ico path"));
            res.set("ProductName", "todoru");
            res.set("FileDescription", "todoru Desktop Todo");
            if let Err(e) = res.compile() {
                panic!("failed to embed Windows icon resource: {e}");
            }
        }
    }
}

/// Encodes a standard Windows ICO with 32-bit BGRA BMP+AND-mask frames (16, 24, 32, 48, 64)
/// for universal Explorer/Start Menu/NSIS compatibility, plus a crisp 256x256 PNG frame.
fn build_multi_res_ico(src: &DynamicImage) -> Vec<u8> {
    let sizes: &[u32] = &[16, 24, 32, 48, 64, 256];
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &sz in sizes {
        let resized = src.resize_exact(sz, sz, FilterType::Lanczos3);
        let data = if sz == 256 {
            let mut buf = Cursor::new(Vec::new());
            resized
                .write_to(&mut buf, ImageFormat::Png)
                .expect("encode 256px PNG frame");
            buf.into_inner()
        } else {
            encode_ico_bmp_frame(&resized)
        };
        frames.push((sz, data));
    }

    let count = frames.len() as u16;
    let header_len = 6usize + (frames.len() * 16);
    let total_len: usize = header_len + frames.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total_len);

    // ICONDIR header
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    out.extend_from_slice(&count.to_le_bytes());

    // ICONDIRENTRY table
    let mut offset = header_len as u32;
    for (sz, data) in &frames {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bit count
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }

    for (_, data) in frames {
        out.extend_from_slice(&data);
    }
    out
}

fn encode_ico_bmp_frame(img: &DynamicImage) -> Vec<u8> {
    let rgba = img.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let mask_row_bytes = (w.div_ceil(32) * 4) as usize;
    let xor_size = (w * h * 4) as usize;
    let and_size = mask_row_bytes * h as usize;

    let mut buf = Vec::with_capacity(40 + xor_size + and_size);
    // BITMAPINFOHEADER (40 bytes); biHeight is doubled (XOR + AND masks)
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(w as i32).to_le_bytes());
    buf.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // planes
    buf.extend_from_slice(&32u16.to_le_bytes()); // bpp
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA XOR bitmap
    for y in (0..h).rev() {
        for x in 0..w {
            let p = rgba.get_pixel(x, y).0;
            buf.push(p[2]); // B
            buf.push(p[1]); // G
            buf.push(p[0]); // R
            buf.push(p[3]); // A
        }
    }

    // Bottom-up 1bpp AND mask (1 = transparent, 0 = opaque)
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row_bytes];
        for x in 0..w {
            if rgba.get_pixel(x, y).0[3] < 16 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        buf.extend_from_slice(&row);
    }

    buf
}

fn generate_slint_tokens(path: &Path) -> String {
    let raw = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let root: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", path.display()));

    let str_at = |obj: &Value, k: &str| -> String {
        obj.get(k)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("missing string token `{k}` in {}", path.display()))
            .to_string()
    };

    let dark = &root["bases"]["dark"];
    let light = &root["bases"]["light"];
    let sem = &root["semantic"];
    let geom = &root["geometry"];
    let accents = root["accents"]
        .as_array()
        .expect("accents array in theme-tokens.json");
    assert!(!accents.is_empty(), "expected at least 1 accent preset");

    let default_dark = root["defaults"]["mode"].as_str().unwrap_or("dark") != "light";
    let default_accent_str = root["defaults"]["accent"].as_str().unwrap_or("yellow");
    let default_accent_id = accents
        .iter()
        .position(|a| a["id"].as_str() == Some(default_accent_str))
        .unwrap_or(0);

    let default_opacity_pct = root["defaults"]["opacity_pct"].as_i64().unwrap_or(100).clamp(0, 100);
    let default_show_decor = root["defaults"]["show_decor"].as_bool().unwrap_or(false);

    let mut out = String::from(
        "// AUTO-GENERATED from design/theme-tokens.json by crates/desktop/build.rs\n\
         // Do not edit directly; update design/theme-tokens.json instead.\n\n\
         export global Theme {\n",
    );
    out.push_str(&format!(
        "    in-out property <bool> is-dark: {};\n",
        if default_dark { "true" } else { "false" }
    ));
    out.push_str(&format!(
        "    in-out property <int> accent-id: {};\n",
        default_accent_id
    ));
    out.push_str(&format!(
        "    in-out property <int> bg-opacity-pct: {};\n",
        default_opacity_pct
    ));
    out.push_str(&format!(
        "    in-out property <bool> show-decor: {};\n",
        if default_show_decor { "true" } else { "false" }
    ));
    out.push_str("    out property <float> bg-alpha: clamp(bg-opacity-pct, 0, 100) / 100.0;\n\n");

    // Geometry tokens
    out.push_str(&format!(
        "    out property <length> radius-none: {}px;\n",
        geom["radius_none"].as_f64().unwrap_or(0.0)
    ));
    out.push_str(&format!(
        "    out property <length> radius-micro: {}px;\n",
        geom["radius_micro"].as_f64().unwrap_or(1.0)
    ));
    out.push_str(&format!(
        "    out property <length> chamfer-sm: {}px;\n",
        geom["chamfer_sm"].as_f64().unwrap_or(5.0)
    ));
    out.push_str(&format!(
        "    out property <length> chamfer-md: {}px;\n",
        geom["chamfer_md"].as_f64().unwrap_or(8.0)
    ));
    out.push_str(&format!(
        "    out property <length> border-w: {}px;\n\n",
        geom["border_width"].as_f64().unwrap_or(1.0)
    ));

    // Base palette tokens (dark / light reactive; main surfaces respect bg-alpha)
    let alpha_keys = [
        ("bg", "bg"),
        ("surface_1", "surface-1"),
        ("surface_2", "surface-2"),
        ("input_bg", "input-bg"),
    ];
    for (json_k, slint_k) in alpha_keys {
        let d = str_at(dark, json_k);
        let l = str_at(light, json_k);
        out.push_str(&format!(
            "    out property <color> {slint_k}: (is-dark ? {d} : {l}).with-alpha(bg-alpha);\n"
        ));
    }

    let base_keys = [
        ("bg_solid", "bg-solid"),
        ("menu_bg", "menu-bg"),
        ("row_hover", "row-hover"),
        ("row_editing", "row-editing"),
        ("border", "border"),
        ("border_subtle", "border-subtle"),
        ("border_strong", "border-strong"),
        ("corner", "corner"),
        ("text", "text"),
        ("text_muted", "text-muted"),
        ("text_dim", "text-dim"),
        ("text_done", "text-done"),
        ("text_deleted", "text-deleted"),
        ("guide_line", "guide-line"),
        ("hazard_alt", "hazard-alt"),
        ("cyan", "cyan"),
        ("cyan_soft", "cyan-soft"),
        ("cyan_border", "cyan-border"),
    ];
    for (json_k, slint_k) in base_keys {
        let d = str_at(dark, json_k);
        let l = str_at(light, json_k);
        out.push_str(&format!(
            "    out property <color> {slint_k}: is-dark ? {d} : {l};\n"
        ));
    }
    out.push('\n');

    // Semantic tokens
    let sem_keys = [
        ("prio_high", "prio-high"),
        ("prio_high_bg", "prio-high-bg"),
        ("prio_high_hover", "prio-high-hover"),
        ("prio_urgent", "prio-urgent"),
        ("prio_urgent_bg", "prio-urgent-bg"),
        ("prio_urgent_hover", "prio-urgent-hover"),
        ("prio_urgent_border", "prio-urgent-border"),
        ("scrim", "scrim"),
    ];
    for (json_k, slint_k) in sem_keys {
        out.push_str(&format!(
            "    out property <color> {slint_k}: {};\n",
            str_at(sem, json_k)
        ));
    }
    out.push('\n');

    // Accent swatches (constants for Settings picker)
    for a in accents {
        let id = str_at(a, "id");
        let fill = str_at(a, "fill");
        out.push_str(&format!("    out property <color> swatch-{id}: {fill};\n"));
    }
    out.push('\n');

    // Reactive accent tokens (accent, on-accent, accent-ink, accent-border, accent-soft)
    let build_switch = |field: &str| -> String {
        let mut expr = str_at(&accents[0], field);
        for (idx, a) in accents.iter().enumerate().skip(1).rev() {
            let val = str_at(a, field);
            expr = format!("accent-id == {idx} ? {val} : ({expr})");
        }
        expr
    };
    let build_dual_switch = |dark_field: &str, light_field: &str| -> String {
        let d_expr = build_switch(dark_field);
        let l_expr = build_switch(light_field);
        format!("is-dark ? ({d_expr}) : ({l_expr})")
    };

    out.push_str(&format!(
        "    out property <color> accent: {};\n",
        build_switch("fill")
    ));
    out.push_str(&format!(
        "    out property <color> on-accent: {};\n",
        build_switch("on_fill")
    ));
    out.push_str(&format!(
        "    out property <color> accent-ink: {};\n",
        build_dual_switch("ink_dark", "ink_light")
    ));
    out.push_str(&format!(
        "    out property <color> accent-border: {};\n",
        build_dual_switch("border_dark", "border_light")
    ));
    out.push_str(&format!(
        "    out property <color> accent-soft: {};\n",
        build_dual_switch("soft_dark", "soft_light")
    ));

    out.push_str("}\n");
    out
}

/// Writes a tiny 16x16 transparent PNG with a single crisp 1px dot at (8, 8)
/// for zero-overhead repeating technical dot-matrix background texture in Slint.
fn write_dot_grid_tile(path: &Path, rgba: [u8; 4]) {
    let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 0, 0]));
    img.put_pixel(8, 8, image::Rgba(rgba));
    img.save_with_format(path, ImageFormat::Png)
        .unwrap_or_else(|e| panic!("failed to write dot grid tile {}: {e}", path.display()));
}
