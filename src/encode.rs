//! Writing a capture as a PNG file.
//!
//! The OS layer stops at pixels ([`crate::backend::Image`]), so the file format
//! lives here: the command line uses it for `screenshot -o`, and the future MCP
//! server can keep sending the same in-memory image elsewhere instead.

use std::io::Cursor;

use crate::backend::Image;

/// `image` encoded as the bytes of an 8-bit RGBA PNG.
pub fn png(image: &Image) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(Cursor::new(&mut bytes), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("cannot start writing the PNG: {error}"))?;
    writer
        .write_image_data(&image.rgba)
        .map_err(|error| format!("cannot write the PNG pixels: {error}"))?;
    writer
        .finish()
        .map_err(|error| format!("cannot finish the PNG: {error}"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_round_trips_with_the_same_size_and_pixels() {
        let image = Image {
            width: 2,
            height: 2,
            rgba: vec![
                1, 2, 3, 255, 4, 5, 6, 255, // first row
                7, 8, 9, 255, 10, 11, 12, 255,
            ],
        };

        let bytes = png(&image).expect("encoding an image cannot fail");

        let mut reader = png::Decoder::new(Cursor::new(bytes))
            .read_info()
            .expect("the encoded bytes are a PNG");
        let mut decoded = vec![0; reader.output_buffer_size().expect("a known size")];
        let info = reader.next_frame(&mut decoded).expect("a readable frame");
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        decoded.truncate(info.buffer_size());
        assert_eq!(decoded, image.rgba);
    }
}
