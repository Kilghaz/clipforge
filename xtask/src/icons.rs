//! Regenerates the application icons from `assets/icon.svg`.

use std::process::Command;

use anyhow::{Context, Result, bail};

const SIZES: &[u32] = &[16, 32, 64, 128, 256, 512, 1024];
const ICO_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256];

pub(crate) fn run() -> Result<()> {
    let root = crate::fixtures::workspace_root()?;
    let svg = root.join("assets/icon.svg");
    let out = root.join("assets/icons");
    std::fs::create_dir_all(&out)?;

    let svg = std::fs::read(&svg).context("reading assets/icon.svg")?;

    for size in SIZES {
        std::fs::write(
            out.join(format!("{size}x{size}.png")),
            render_png(&svg, *size)?,
        )?;
    }
    std::fs::copy(out.join("512x512.png"), out.join("icon.png"))?;

    // Windows .ico: PNG-compressed frames at every size Explorer asks for.
    let frames = ICO_SIZES
        .iter()
        .map(|&size| Ok((size, render_png(&svg, size)?)))
        .collect::<Result<Vec<_>>>()?;
    std::fs::write(out.join("icon.ico"), write_ico(&frames))?;

    if cfg!(target_os = "macos") {
        let iconset = out.join("icon.iconset");
        std::fs::create_dir_all(&iconset)?;
        for (name, size) in [
            ("icon_16x16.png", 16),
            ("icon_16x16@2x.png", 32),
            ("icon_32x32.png", 32),
            ("icon_32x32@2x.png", 64),
            ("icon_128x128.png", 128),
            ("icon_128x128@2x.png", 256),
            ("icon_256x256.png", 256),
            ("icon_256x256@2x.png", 512),
            ("icon_512x512.png", 512),
            ("icon_512x512@2x.png", 1024),
        ] {
            std::fs::copy(out.join(format!("{size}x{size}.png")), iconset.join(name))?;
        }
        run_cmd(
            Command::new("iconutil")
                .args(["-c", "icns", "-o"])
                .arg(out.join("icon.icns"))
                .arg(&iconset),
        )?;
        std::fs::remove_dir_all(&iconset)?;
    } else {
        eprintln!("skipping icon.icns (needs macOS iconutil)");
    }
    println!("icons written to {}", out.display());
    Ok(())
}

/// Renders the SVG at `size` x `size` pixels into an RGBA PNG.
fn render_png(svg: &[u8], size: u32) -> Result<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default())
        .context("parsing icon.svg")?;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size, size).context("icon size must be non-zero")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().context("encoding icon png")
}

/// Packs PNG frames (size, png bytes) into an `.ico` file.
fn write_ico(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len() as u32;
    for (size, png) in frames {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in frames {
        out.extend_from_slice(png);
    }
    out
}

pub(crate) fn run_cmd(cmd: &mut Command) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("failed to start {:?}", cmd.get_program()))?;
    if !status.success() {
        bail!("{:?} exited with {status}", cmd.get_program());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::tiny_skia::Pixmap;

    fn icon_svg() -> Vec<u8> {
        let root = crate::fixtures::workspace_root().unwrap();
        std::fs::read(root.join("assets/icon.svg")).unwrap()
    }

    fn corners_transparent(pm: &Pixmap) -> bool {
        let (w, h) = (pm.width(), pm.height());
        [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)]
            .iter()
            .all(|&(x, y)| pm.pixel(x, y).unwrap().alpha() == 0)
    }

    #[test]
    fn ico_header_lists_every_frame() {
        let ico = write_ico(&[(16, vec![1, 2, 3]), (256, vec![4, 5])]);
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        let e0 = &ico[6..22];
        assert_eq!((e0[0], e0[1], e0[2], e0[3]), (16, 16, 0, 0));
        assert_eq!(u16::from_le_bytes([e0[4], e0[5]]), 1);
        assert_eq!(u16::from_le_bytes([e0[6], e0[7]]), 32);
        assert_eq!(u32::from_le_bytes(e0[8..12].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(e0[12..16].try_into().unwrap()), 38);
        let e1 = &ico[22..38];
        assert_eq!((e1[0], e1[1]), (0, 0));
        assert_eq!(u32::from_le_bytes(e1[8..12].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(e1[12..16].try_into().unwrap()), 41);
        assert_eq!(&ico[38..], &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn rendering_keeps_the_corners_transparent() {
        let png = render_png(&icon_svg(), 64).unwrap();
        let pm = Pixmap::decode_png(&png).unwrap();
        assert!(corners_transparent(&pm));
        assert_eq!(pm.pixel(32, 32).unwrap().alpha(), 255);
    }

    #[test]
    fn committed_icons_have_transparent_corners() {
        let dir = crate::fixtures::workspace_root()
            .unwrap()
            .join("assets/icons");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "png") {
                let pm = Pixmap::decode_png(&std::fs::read(&path).unwrap()).unwrap();
                assert!(corners_transparent(&pm), "{}", path.display());
                n += 1;
            }
        }
        assert!(n >= SIZES.len());
    }

    #[test]
    fn committed_ico_holds_seven_sizes_with_alpha() {
        let root = crate::fixtures::workspace_root().unwrap();
        let ico = std::fs::read(root.join("assets/icons/icon.ico")).unwrap();
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);
        let mut sizes = Vec::new();
        for i in 0..7 {
            let e = &ico[6 + 16 * i..22 + 16 * i];
            sizes.push(if e[0] == 0 { 256 } else { u32::from(e[0]) });
            let len = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
            let png = &ico[off..off + len];
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!(png[25], 6, "frame {i} is not RGBA");
        }
        assert_eq!(sizes, ICO_SIZES);
    }
}
