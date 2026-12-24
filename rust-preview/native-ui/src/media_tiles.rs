//! Slint software sampling is nearest-neighbour. Rasterize the square cover
//! directly from the original crop, never a downsample of the long side.
use image::{RgbaImage, imageops};

pub fn physical_edge(logical: u32, scale: f32) -> u32 {
    ((logical as f32 * scale).round() as u32).clamp(1, 768)
}

pub fn square(pixels: &RgbaImage, edge: u32) -> RgbaImage {
    let (w, h) = pixels.dimensions();
    let n = w.min(h);
    if n == 0 {
        return RgbaImage::default();
    }
    let cover = imageops::crop_imm(pixels, (w - n) / 2, (h - n) / 2, n, n);
    let size = edge.clamp(1, 768);
    imageops::resize(&*cover, size, size, imageops::FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_density_and_cover_do_not_depend_on_long_side() {
        for (scale, px) in [
            (1., 186),
            (134. / 96., 260),
            (1.5, 279),
            (2., 372),
            (3., 558),
        ] {
            assert_eq!(physical_edge(186, scale), px);
        }
        let src = RgbaImage::from_fn(192, 192, |x, y| {
            image::Rgba([x as u8, y as u8, (x * y) as u8, 255])
        });
        for (w, h) in [(900, 192), (192, 900), (192, 192)] {
            let mut wide = RgbaImage::new(w, h);
            imageops::replace(
                &mut wide,
                &src,
                ((w - 192) / 2).into(),
                ((h - 192) / 2).into(),
            );
            assert_eq!(square(&wide, 192), src);
            assert_eq!(square(&wide, 260), square(&src, 260));
        }
    }
    #[test]
    fn downsampling_fine_lines_filters_instead_of_skipping_pixels() {
        let src = RgbaImage::from_fn(1040, 1040, |x, _| {
            image::Rgba([((x % 2) * 255) as u8, 0, 0, 255])
        });
        let img = square(&src, 260);
        assert!(img.rows().all(|mut row| {
            row.by_ref()
                .skip(3)
                .take(254)
                .all(|c| (125..=130).contains(&c[0]))
        }));
    }
}
