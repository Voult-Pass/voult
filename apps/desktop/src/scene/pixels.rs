//! Dots to pictures GPUI can paint. It takes files, not pixels, and scales
//! pictures softly, so a dot has to be its full size in the file already. BMP
//! is the one format that costs next to nothing to write.

fn header(size: usize, data_at: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    out.extend(b"BM");
    out.extend((size as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend((data_at as u32).to_le_bytes());
    out
}

/// A picture with a colour for every pixel.
pub fn colours(pixels: &[[u8; 3]], width: usize) -> Vec<u8> {
    let height = pixels.len() / width;
    let row_size = (width * 3).next_multiple_of(4);
    let data_at = 14 + 40;
    let mut out = header(data_at + row_size * height, data_at);
    for v in [
        40,
        width as u32,
        height as u32,
        1 | 24 << 16,
        0,
        0,
        0,
        0,
        0,
        0,
    ] {
        out.extend(v.to_le_bytes());
    }
    let mut line = vec![0; row_size];
    for row in pixels.chunks_exact(width).rev() {
        for ([r, g, b], at) in row.iter().zip(line.as_chunks_mut::<3>().0) {
            at.copy_from_slice(&[*b, *g, *r]);
        }
        out.extend_from_slice(&line);
    }
    out
}
