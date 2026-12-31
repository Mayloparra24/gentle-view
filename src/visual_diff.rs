//! Compare stored screenshots without consulting a desktop backend.
use std::fs::File;
use std::io::{BufReader, Write};

use gentle_view::{backend::Image, encode};
use serde_json::json;

fn decode(path: &str) -> Result<Image, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    let info = decoder
        .read_header_info()
        .map_err(|error| error.to_string())?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err("expected a static RGBA8 PNG".into());
    }
    let (width, height) = (info.width, info.height);
    // png limits its own allocations, not the caller's frame buffer.
    let pixels = u64::from(width) * u64::from(height);
    if pixels > 128 * 1024 * 1024 / 4 {
        return Err(format!("decoded {width}x{height} image exceeds 128 MiB"));
    }
    let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
    if reader.info().animation_control.is_some() {
        return Err("expected a static RGBA8 PNG".into());
    }
    let mut rgba = vec![0; pixels as usize * 4];
    reader
        .next_frame(&mut rgba)
        .map_err(|error| error.to_string())?;
    reader.finish().map_err(|error| error.to_string())?;
    Ok(Image {
        width,
        height,
        rgba,
    })
}

pub fn run(base: &str, head: &str, diff: &str, tolerance: u8, json: bool) -> Result<(), String> {
    let read =
        |path: &str| decode(path).map_err(|error| format!("cannot read PNG {path}: {error}"));
    let mut mask = read(base)?;
    let other = read(head)?;
    let (width, height) = (mask.width, mask.height);
    if (width, height) != (other.width, other.height) {
        return Err(format!(
            "incompatible PNG dimensions: base {width}x{height}, head {}x{}",
            other.width, other.height
        ));
    }

    let total_pixels = width * height;
    let mut changed_pixels = 0u32;
    let (base_pixels, _) = mask.rgba.as_chunks_mut::<4>();
    let (head_pixels, _) = other.rgba.as_chunks::<4>();
    for (before, after) in base_pixels.iter_mut().zip(head_pixels) {
        if before
            .iter()
            .zip(after)
            .any(|(&a, &b)| a.abs_diff(b) > tolerance)
        {
            changed_pixels += 1;
            before.copy_from_slice(&[255, 0, 255, 255]);
        } else {
            before.fill(0);
        }
    }
    drop(other);
    let changed_percent = 100.0 * f64::from(changed_pixels) / f64::from(total_pixels);
    let bytes = encode::png(&mask)?;
    let mut file =
        File::create_new(diff).map_err(|error| format!("cannot create {diff}: {error}"))?;
    file.write_all(&bytes)
        .map_err(|error| format!("cannot write {diff}: {error}"))?;

    if json {
        crate::print_json(&json!({
            "base": base, "head": head, "diff": diff,
            "width": width, "height": height, "tolerance": tolerance,
            "changed_pixels": changed_pixels, "total_pixels": total_pixels,
            "changed_percent": changed_percent
        }))
    } else {
        println!(
            "diff: {diff}\nchanged: {changed_pixels}/{total_pixels} pixels ({changed_percent:.2}%)"
        );
        Ok(())
    }
}
