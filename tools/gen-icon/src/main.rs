//! Renders the Treecraft app icon: a cushion-shaded treemap on a rounded dark tile.
//!
//! The icon is drawn procedurally so every size is rendered natively (no downscaling blur) and
//! the output is reproducible. Writes `icon.png` (256 px, used for the window icon) and
//! `icon.ico` (16–256 px, embedded in the Windows executable) to the output directory.
//!
//! ```text
//! cargo run -p gen-icon -- crates/tc-gui/assets
//! ```

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::{ExtendedColorType, ImageFormat, RgbaImage};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Directory to write `icon.png` and `icon.ico` to.
    #[arg(default_value = "crates/tc-gui/assets")]
    out: PathBuf,
}

const ICO_SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];
const PNG_SIZE: u32 = 256;
/// Supersamples per pixel along each axis.
const SS: u32 = 5;

/// Treemap cells in the unit square of the inner area: `(x, y, w, h, rgb)`.
const CELLS: [(f32, f32, f32, f32, [u8; 3]); 7] = [
    (0.00, 0.00, 0.58, 0.62, [0x4c, 0xb8, 0x6a]), // green
    (0.00, 0.62, 0.58, 0.38, [0x3f, 0x8c, 0xe0]), // blue
    (0.58, 0.00, 0.42, 0.44, [0xf0, 0x94, 0x3c]), // orange
    (0.58, 0.44, 0.42, 0.30, [0x9a, 0x6b, 0xdc]), // purple
    (0.58, 0.74, 0.22, 0.26, [0xf2, 0xc9, 0x3e]), // yellow
    (0.80, 0.74, 0.20, 0.13, [0xe0, 0x5a, 0x5a]), // red
    (0.80, 0.87, 0.20, 0.13, [0x36, 0xb5, 0xb0]), // teal
];

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;

    let png_path = args.out.join("icon.png");
    render(PNG_SIZE)
        .save_with_format(&png_path, ImageFormat::Png)
        .with_context(|| format!("writing {}", png_path.display()))?;

    let frames = ICO_SIZES
        .iter()
        .map(|&s| IcoFrame::as_png(render(s).as_raw(), s, s, ExtendedColorType::Rgba8))
        .collect::<Result<Vec<_>, _>>()?;
    let ico_path = args.out.join("icon.ico");
    let file =
        File::create(&ico_path).with_context(|| format!("creating {}", ico_path.display()))?;
    IcoEncoder::new(BufWriter::new(file)).encode_images(&frames)?;

    println!("wrote {} and {}", png_path.display(), ico_path.display());
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct RoundRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
}

impl RoundRect {
    fn contains(&self, x: f32, y: f32) -> bool {
        // Cells can be tiny at 16 px; never let the radius exceed half the shorter side.
        let r = self.r.min((self.x1 - self.x0).min(self.y1 - self.y0) / 2.0);
        let cx = x.clamp(self.x0 + r, self.x1 - r);
        let cy = y.clamp(self.y0 + r, self.y1 - r);
        let (dx, dy) = (x - cx, y - cy);
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1 && dx * dx + dy * dy <= r * r
    }
}

/// Renders the icon at `size`×`size` pixels. Coordinates are in the unit square.
fn render(size: u32) -> RgbaImage {
    let px = 1.0 / size as f32;
    // Small sizes get proportionally wider gaps and margins so the cells stay distinct.
    let margin = 0.03f32.max(0.5 * px);
    let tile = RoundRect {
        x0: margin,
        y0: margin,
        x1: 1.0 - margin,
        y1: 1.0 - margin,
        r: 0.2,
    };
    let inset = 0.13f32.max(2.0 * px);
    let gap = 0.028f32.max(1.0 * px);
    let span = 1.0 - 2.0 * inset + gap;
    let cells: Vec<_> = CELLS
        .iter()
        .map(|&(x, y, w, h, rgb)| {
            let rect = RoundRect {
                x0: inset + x * span,
                y0: inset + y * span,
                x1: inset + (x + w) * span - gap,
                y1: inset + (y + h) * span - gap,
                r: 0.022f32.max(0.5 * px),
            };
            (rect, rgb)
        })
        .collect();

    RgbaImage::from_fn(size, size, |px_x, px_y| {
        let mut acc = [0f32; 4];
        for sy in 0..SS {
            for sx in 0..SS {
                let x = (px_x as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                let y = (px_y as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                if !tile.contains(x, y) {
                    continue;
                }
                let rgb = cells
                    .iter()
                    .find(|(r, _)| r.contains(x, y))
                    .map_or_else(|| background(y), |(r, rgb)| cushion(r, *rgb, x, y));
                acc[0] += rgb[0];
                acc[1] += rgb[1];
                acc[2] += rgb[2];
                acc[3] += 1.0;
            }
        }
        if acc[3] == 0.0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        // Colour channels are averaged over covered samples only (straight alpha).
        let c = |v: f32| (v / acc[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        let a = (acc[3] / (SS * SS) as f32 * 255.0).round() as u8;
        image::Rgba([c(acc[0]), c(acc[1]), c(acc[2]), a])
    })
}

/// Dark slate tile with a subtle top-to-bottom gradient.
fn background(y: f32) -> [f32; 3] {
    let top = [0x2a as f32, 0x31 as f32, 0x3e as f32];
    let bottom = [0x16 as f32, 0x1a as f32, 0x23 as f32];
    std::array::from_fn(|i| (top[i] + (bottom[i] - top[i]) * y) / 255.0)
}

/// WinDirStat-style cushion shading: a parabolic bump lit from the top left.
fn cushion(r: &RoundRect, rgb: [u8; 3], x: f32, y: f32) -> [f32; 3] {
    let u = (x - r.x0) / (r.x1 - r.x0);
    let v = (y - r.y0) / (r.y1 - r.y0);
    let height = 0.28;
    let (dzdu, dzdv) = (
        4.0 * height * (1.0 - 2.0 * u),
        4.0 * height * (1.0 - 2.0 * v),
    );
    let n = normalize([-dzdu, -dzdv, 1.0]);
    let light = normalize([-1.0, -1.4, 2.2]);
    let flat = light[2];
    let lambert = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
    let k = 0.5 + 0.6 * lambert / flat;
    rgb.map(|c| (f32::from(c) / 255.0 * k).min(1.0))
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / len)
}
