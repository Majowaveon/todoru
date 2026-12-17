use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;
use std::path::{Path, PathBuf};

fn main() {
    slint_build::compile("ui/app.slint").expect("failed to compile Slint UI");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let icon_png_path = repo_root.join("assets").join("todoru-icon.png");
    println!("cargo:rerun-if-changed={}", icon_png_path.display());

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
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
