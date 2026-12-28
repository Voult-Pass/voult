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

/// A square of `side` dots in one colour: those for which `on` says so, and
/// nothing in between.
pub fn stencil(
    side: usize,
    cell: usize,
    [r, g, b]: [u8; 3],
    on: impl Fn(usize, usize) -> bool,
) -> Vec<u8> {
    let width = side * cell;
    let data_at = 14 + 108;
    let mut out = header(data_at + width * width * 4, data_at);
    let masks = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
    let size = width as u32;
    for v in [108, size, size, 1 | 32 << 16, 3, 0, 0, 0, 0, 0] {
        out.extend(u32::to_le_bytes(v));
    }
    out.extend(masks.into_iter().flat_map(u32::to_le_bytes));
    // The colour space, and its numbers, which "sRGB" makes unused.
    out.extend(b"BGRs");
    out.extend([0; 48]);
    for y in (0..width).rev() {
        for x in 0..width {
            let alpha = if on(x / cell, y / cell) { 255 } else { 0 };
            out.extend([b, g, r, alpha]);
        }
    }
    out
}
