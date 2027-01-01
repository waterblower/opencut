//! Renders an SVG icon to a macOS `.iconset` folder, keeping transparent pixels transparent.
//! Used by `scripts/release-mac.sh`:
//! `cargo run -p editor --example render_icon -- <icon.svg> <output.iconset>`

use std::path::PathBuf;

use anyhow::{Context, Result};
use resvg::{tiny_skia, usvg};

const POINT_SIZES: [u32; 5] = [16, 32, 128, 256, 512];

fn main() -> Result<()> {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let svg_path = arguments.next().context("missing the SVG path")?;
    let iconset_path = arguments.next().context("missing the iconset path")?;

    let svg = std::fs::read(&svg_path).with_context(|| format!("reading {svg_path:?}"))?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())
        .with_context(|| format!("parsing {svg_path:?}"))?;
    std::fs::create_dir_all(&iconset_path).with_context(|| format!("creating {iconset_path:?}"))?;

    for size in POINT_SIZES {
        for (pixel_size, suffix) in [(size, ""), (size * 2, "@2x")] {
            let path = iconset_path.join(format!("icon_{size}x{size}{suffix}.png"));
            render(&tree, pixel_size)?
                .save_png(&path)
                .with_context(|| format!("writing {path:?}"))?;
        }
    }
    Ok(())
}

fn render(tree: &usvg::Tree, pixel_size: u32) -> Result<tiny_skia::Pixmap> {
    let mut pixmap =
        tiny_skia::Pixmap::new(pixel_size, pixel_size).context("allocating the icon pixels")?;
    let transform = tiny_skia::Transform::from_scale(
        pixel_size as f32 / tree.size().width(),
        pixel_size as f32 / tree.size().height(),
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}
