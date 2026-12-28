//! Dots to pictures GPUI can paint. It takes files, not pixels, and scales
//! pictures softly, so a dot has to be its full size in the file already. BMP
//! is the one format that costs next to nothing to write.

/// The usual 8 x 8 Bayer order.
const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// When dot `x`, `y` turns on as light grows from 0 to 1.
pub fn order(x: usize, y: usize) -> f32 {
    (f32::from(BAYER[y % 8][x % 8]) + 0.5) / 64.
}

fn header(size: usize, data_at: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    out.extend(b"BM");
    out.extend((size as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend((data_at as u32).to_le_bytes());
    out
}

/// One byte per pixel and a palette. Every dot is `cell` pixels wide and high.
pub fn picture(dots: &[u8], columns: usize, cell: usize, palette: &[[u8; 3]]) -> Vec<u8> {
    let (width, height) = (columns * cell, dots.len() / columns * cell);
    let row_size = width.next_multiple_of(4);
    let data_at = 14 + 40 + palette.len() * 4;
    let mut out = header(data_at + row_size * height, data_at);
    for v in [40, width as u32, height as u32, 1 | 8 << 16, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend((palette.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    for [r, g, b] in palette {
        out.extend([*b, *g, *r, 0]);
    }
    // From the bottom up, as the format wants it.
    let mut line = vec![0; row_size];
    for row in dots.chunks_exact(columns).rev() {
        for (dot, pixels) in row.iter().zip(line.chunks_mut(cell)) {
            pixels.fill(*dot);
        }
        for _ in 0..cell {
            out.extend_from_slice(&line);
        }
    }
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
        for ([r, g, b], at) in row.iter().zip(line.chunks_exact_mut(3)) {
            at.copy_from_slice(&[*b, *g, *r]);
        }
        out.extend_from_slice(&line);
    }
    out
}

/// One colour, as strong at every pixel as `ink` says.
pub fn stencil(
    (width, height): (usize, usize),
    [r, g, b]: [u8; 3],
    ink: impl Fn(usize, usize) -> u8,
) -> Vec<u8> {
    let data_at = 14 + 108;
    let mut out = header(data_at + width * height * 4, data_at);
    let masks = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
    for v in [
        108,
        width as u32,
        height as u32,
        1 | 32 << 16,
        3,
        0,
        0,
        0,
        0,
        0,
    ] {
        out.extend(u32::to_le_bytes(v));
    }
    out.extend(masks.into_iter().flat_map(u32::to_le_bytes));
    // The colour space, and its numbers, which "sRGB" makes unused.
    out.extend(b"BGRs");
    out.extend([0; 48]);
    for y in (0..height).rev() {
        for x in 0..width {
            let alpha = ink(x, y);
            out.extend([b, g, r, alpha]);
        }
    }
    out
}
