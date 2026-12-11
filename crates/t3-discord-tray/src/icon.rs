//! Tray icon: the T3 Code logo with a small status badge drawn on top.

use ksni::Icon;

const LOGO_22: &[u8] = include_bytes!("../../../assets/icons/t3code-22.png");
const LOGO_32: &[u8] = include_bytes!("../../../assets/icons/t3code-32.png");
const LOGO_64: &[u8] = include_bytes!("../../../assets/icons/t3code-64.png");

/// Sizes [`render`] can produce (one embedded PNG each).
pub const SIZES: [i32; 3] = [22, 32, 64];

/// The embedded logo for `size` as RGBA8 pixels.
fn logo_rgba(size: i32) -> Vec<u8> {
    let bytes = match size {
        22 => LOGO_22,
        32 => LOGO_32,
        _ => LOGO_64,
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().expect("embedded logo is a valid PNG");
    let mut buf = vec![0; reader.output_buffer_size().expect("embedded logo fits in memory")];
    let frame = reader.next_frame(&mut buf).expect("embedded logo decodes");
    assert_eq!(
        (frame.color_type, frame.bit_depth, frame.width as i32),
        (png::ColorType::Rgba, png::BitDepth::Eight, size),
        "embedded logo must be {size}px RGBA8"
    );
    buf.truncate(frame.buffer_size());
    buf
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    None,
    Working,
    Waiting,
    Problem,
    Paused,
}

fn badge_rgb(b: Badge) -> Option<[u8; 3]> {
    match b {
        Badge::None => None,
        Badge::Working => Some([0x3b, 0xa5, 0x5d]),
        Badge::Waiting => Some([0xf0, 0xb2, 0x32]),
        Badge::Problem => Some([0xed, 0x42, 0x45]),
        Badge::Paused => Some([0x94, 0x9b, 0xa4]),
    }
}

/// ARGB32 (network byte order) icon of `size`×`size`; `size` must be one of [`SIZES`].
pub fn render(size: i32, badge: Badge) -> Icon {
    let s = size as f32;
    let logo = logo_rgba(size);
    let mut data = Vec::with_capacity(logo.len());
    let badge_c = (s * 0.78, s * 0.78);
    let badge_r = s * 0.22;
    for (i, px) in logo.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = ((i as i32 % size) as f32 + 0.5, (i as i32 / size) as f32 + 0.5);
        let (mut rgb, mut a) = ([px[0], px[1], px[2]], px[3]);
        if let Some(bc) = badge_rgb(badge) {
            let d = ((x - badge_c.0).powi(2) + (y - badge_c.1).powi(2)).sqrt();
            if d < badge_r + 1.5 {
                // dark ring around the badge
                rgb = [0x13, 0x14, 0x16];
                a = 0xff;
            }
            if d < badge_r {
                rgb = bc;
            }
        }
        data.extend_from_slice(&[a, rgb[0], rgb[1], rgb[2]]);
    }
    Icon { width: size, height: size, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_every_size() {
        for size in SIZES {
            let icon = render(size, Badge::Working);
            assert_eq!(icon.data.len(), (size * size * 4) as usize);
            // centre of the badge is opaque green
            let i = ((size as f32 * 0.78) as i32 * size + (size as f32 * 0.78) as i32) as usize * 4;
            assert_eq!(icon.data[i..i + 4], [0xff, 0x3b, 0xa5, 0x5d]);
        }
    }
}
