//! Build and verify a GPU-ready BC7 mip payload. Input is linear RGBA8.
use texture_compressor::{encode, Effort, Format, ImageView, Settings};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut rgba = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            rgba.extend([x * 32, y * 32, 128u8, 255]);
        }
    }
    let mut bytes = Vec::new();
    let mut width = 8usize;
    loop {
        let view = ImageView::rgba8(&rgba, width as u32, width as u32, width * 4)?;
        let mip = encode(view, &Settings::new(Format::Bc7, Effort::Balanced))?;
        assert_eq!(mip.len(), width.div_ceil(4).pow(2) * 16);
        println!("{width}x{width}: offset={} size={}", bytes.len(), mip.len());
        bytes.extend(mip);
        if width == 1 {
            break;
        }
        let mut next = Vec::new();
        for y in (0..width).step_by(2) {
            for x in (0..width).step_by(2) {
                for c in 0..4 {
                    let i = (y * width + x) * 4 + c;
                    let sum: u16 = [i, i + 4, i + 4 * width, i + 4 * width + 4]
                        .iter()
                        .map(|&j| u16::from(rgba[j]))
                        .sum();
                    next.push(((sum + 2) / 4) as u8);
                }
            }
        }
        rgba = next;
        width /= 2;
    }
    assert_eq!(bytes.len(), 112);
    if let Some(path) = std::env::args_os().nth(1) {
        use std::io::Write;
        std::fs::File::create_new(path)?.write_all(&bytes)?;
    }
    Ok(())
}
