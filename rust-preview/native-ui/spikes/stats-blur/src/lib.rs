//! Isolated native variable-radius backdrop blur candidate for Stats Monitor.
//!
//! `configure_backdrop` supplies a Windows physical-pixel backdrop behind a
//! caller-owned Slint HWND without replacing its render target. Production
//! samples only that client rectangle, excludes both owned HWNDs, and never
//! persists pixels. HostBackdropBrush remains an isolated historical probe.

#[cfg(windows)]
pub mod windows_composition;
#[cfg(windows)]
pub mod windows_host;
#[cfg(windows)]
pub mod windows_integration;
#[cfg(windows)]
pub use windows_integration::{clear_backdrop, configure_backdrop};

/// The UI displays integer physical pixels. Round once, here, and never scale
/// the blur radius by monitor DPI (only the panel corner geometry uses DIP).
pub fn physical_radius_from_percent(percent: f32) -> Result<usize, BlurError> {
    if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
        return Err(BlurError::InvalidRadius);
    }
    Ok((percent * 0.4).round() as usize)
}

/// Three separable running-sum boxes approximate a Gaussian on opaque BGRA.
/// The three supports sum to exactly `radius`: a 1px radius cannot affect any
/// source pixel farther than 1px on either axis. Work is O(width*height), not
/// O(radius*width*height). Scratch buffers are reused by the native host.
pub fn blur_opaque_bgra(
    pixels: &mut [u8],
    scratch: &mut Vec<u8>,
    width: usize,
    height: usize,
    radius: usize,
) -> Result<(), BlurError> {
    if width == 0
        || height == 0
        || width.checked_mul(height).and_then(|v| v.checked_mul(4)) != Some(pixels.len())
    {
        return Err(BlurError::InvalidDimensions);
    }
    if radius > 40 {
        return Err(BlurError::InvalidRadius);
    }
    scratch.resize(pixels.len(), 0);
    // Blur down the rows, turn the image, and do it again for the other axis.
    // Both halves take the same number of steps, so the result ends in `pixels`.
    let (mut from, mut to) = (pixels, scratch.as_mut_slice());
    for (width, height) in [(width, height), (height, width)] {
        for part in 0..3 {
            let support = radius / 3 + usize::from(part < radius % 3);
            if support > 0 {
                box_pass(from, to, width, height, support);
                (from, to) = (to, from);
            }
        }
        transpose(from, to, width, height);
        (from, to) = (to, from);
    }
    Ok(())
}

/// Rounded division by an odd `taps` as a 16-bit high multiply and a shift, which
/// SSE2 has as one instruction. It is exact for every sum a pass can produce: at
/// most 29 taps of 255 (see `radius > 40` above).
#[derive(Clone, Copy)]
struct Average {
    half: u16,
    inverse: u16,
    shift: u32,
}
impl Average {
    fn new(taps: usize) -> Self {
        let shift = taps.ilog2();
        Self {
            half: taps as u16 / 2,
            inverse: (1usize << (16 + shift)).div_ceil(taps) as u16,
            shift,
        }
    }
    #[inline(always)]
    fn of(self, sum: u16) -> u8 {
        let high = ((sum + self.half) as u32 * self.inverse as u32) >> 16;
        (high as u16 >> self.shift) as u8
    }
}

/// Average each pixel with `radius` rows above and below. It keeps one running
/// sum per byte of a row: walking down columns would miss the cache every pixel.
fn box_pass(input: &[u8], output: &mut [u8], width: usize, height: usize, radius: usize) {
    let average = Average::new(radius * 2 + 1);
    let row = width * 4;
    let line = |y: isize| {
        let at = y.clamp(0, height as isize - 1) as usize * row;
        &input[at..at + row]
    };
    let mut sums = vec![0u16; row];
    for offset in -(radius as isize)..=radius as isize {
        for (sum, value) in sums.iter_mut().zip(line(offset)) {
            *sum += *value as u16;
        }
    }
    for (y, out) in output.chunks_exact_mut(row).enumerate() {
        let remove = line(y as isize - radius as isize);
        let add = line((y + radius + 1) as isize);
        for (((out, sum), add), remove) in out.iter_mut().zip(&mut sums).zip(add).zip(remove) {
            *out = average.of(*sum);
            *sum = *sum + *add as u16 - *remove as u16;
        }
        for pixel in out.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
}

/// Small tiles keep both the read and the written lines in the cache.
fn transpose(input: &[u8], output: &mut [u8], width: usize, height: usize) {
    const TILE: usize = 16;
    for top in (0..height).step_by(TILE) {
        for left in (0..width).step_by(TILE) {
            for y in top..(top + TILE).min(height) {
                for x in left..(left + TILE).min(width) {
                    let (from, to) = ((y * width + x) * 4, (x * height + y) * 4);
                    output[to..to + 4].copy_from_slice(&input[from..from + 4]);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurError {
    InvalidDimensions,
    BufferLength,
    InvalidRadius,
    InvalidOpacity,
}

/// Build a normalized, symmetric Gaussian kernel whose support changes with
/// `radius`. Radius is expressed in source pixels, not surface opacity.
pub fn gaussian_kernel(radius: f32) -> Result<Vec<f32>, BlurError> {
    if !radius.is_finite() || !(0.0..=128.0).contains(&radius) {
        return Err(BlurError::InvalidRadius);
    }
    if radius == 0.0 {
        return Ok(vec![1.0]);
    }

    let support = radius.ceil().max(1.0) as i32;
    let sigma = (radius / 2.0).max(0.5);
    let denominator = 2.0 * sigma * sigma;
    let mut kernel = Vec::with_capacity((support * 2 + 1) as usize);
    let mut sum = 0.0;
    for offset in -support..=support {
        let value = (-(offset * offset) as f32 / denominator).exp();
        kernel.push(value);
        sum += value;
    }
    for value in &mut kernel {
        *value /= sum;
    }
    Ok(kernel)
}

/// Blur a supplied RGBA backdrop using a separable Gaussian kernel.
///
/// The source and destination use straight-alpha 8-bit RGBA. Internally the
/// RGB channels are premultiplied before either pass, preventing dark fringes
/// around translucent pixels. `radius` is independent from any later surface
/// alpha operation: callers can blur once and choose opacity separately.
pub fn gaussian_blur_rgba(
    source: &[u8],
    destination: &mut [u8],
    width: usize,
    height: usize,
    radius: f32,
) -> Result<(), BlurError> {
    if width == 0 || height == 0 {
        return Err(BlurError::InvalidDimensions);
    }
    let expected = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(BlurError::InvalidDimensions)?;
    if source.len() != expected || destination.len() != expected {
        return Err(BlurError::BufferLength);
    }
    let kernel = gaussian_kernel(radius)?;
    if kernel.len() == 1 {
        destination.copy_from_slice(source);
        return Ok(());
    }

    let support = (kernel.len() / 2) as isize;
    let mut horizontal = vec![0.0_f32; expected];
    for y in 0..height {
        for x in 0..width {
            let out = (y * width + x) * 4;
            let mut accum = [0.0_f32; 4];
            for (index, weight) in kernel.iter().enumerate() {
                let sample_x =
                    (x as isize + index as isize - support).clamp(0, width as isize - 1) as usize;
                let source_index = (y * width + sample_x) * 4;
                let alpha = source[source_index + 3] as f32 / 255.0;
                accum[0] += source[source_index] as f32 * alpha * weight;
                accum[1] += source[source_index + 1] as f32 * alpha * weight;
                accum[2] += source[source_index + 2] as f32 * alpha * weight;
                accum[3] += alpha * weight;
            }
            horizontal[out..out + 4].copy_from_slice(&accum);
        }
    }

    for y in 0..height {
        for x in 0..width {
            let out = (y * width + x) * 4;
            let mut accum = [0.0_f32; 4];
            for (index, weight) in kernel.iter().enumerate() {
                let sample_y =
                    (y as isize + index as isize - support).clamp(0, height as isize - 1) as usize;
                let sample = (sample_y * width + x) * 4;
                accum[0] += horizontal[sample] * weight;
                accum[1] += horizontal[sample + 1] * weight;
                accum[2] += horizontal[sample + 2] * weight;
                accum[3] += horizontal[sample + 3] * weight;
            }
            let alpha = accum[3].clamp(0.0, 1.0);
            if alpha <= f32::EPSILON {
                destination[out..out + 4].copy_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            destination[out] = (accum[0] / alpha).round().clamp(0.0, 255.0) as u8;
            destination[out + 1] = (accum[1] / alpha).round().clamp(0.0, 255.0) as u8;
            destination[out + 2] = (accum[2] / alpha).round().clamp(0.0, 255.0) as u8;
            destination[out + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

/// Apply monitor surface opacity after backdrop blur. This intentionally does
/// not alter the Gaussian kernel or RGB values, proving alpha is independent.
pub fn apply_surface_alpha(pixels: &mut [u8], alpha: f32) -> Result<(), BlurError> {
    if !pixels.len().is_multiple_of(4) {
        return Err(BlurError::BufferLength);
    }
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return Err(BlurError::InvalidOpacity);
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = (pixel[3] as f32 * alpha).round() as u8;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        apply_surface_alpha, blur_opaque_bgra, gaussian_blur_rgba, gaussian_kernel,
        physical_radius_from_percent, BlurError,
    };
    use super::{box_pass, transpose, Average};

    /// The plain definition: a clamped box average with rounded division.
    fn reference_pass(
        input: &[u8],
        output: &mut [u8],
        width: usize,
        height: usize,
        radius: usize,
        vertical: bool,
    ) {
        let (lines, length, stride) = if vertical {
            (width, height, width * 4)
        } else {
            (height, width, 4)
        };
        let taps = (radius * 2 + 1) as i32;
        for line in 0..lines {
            let base = if vertical { line * 4 } else { line * width * 4 };
            let mut sums = [0i32; 3];
            for offset in -(radius as isize)..=radius as isize {
                let at = base + offset.clamp(0, length as isize - 1) as usize * stride;
                for c in 0..3 {
                    sums[c] += input[at + c] as i32;
                }
            }
            for position in 0..length {
                let at = base + position * stride;
                for c in 0..3 {
                    output[at + c] = ((sums[c] + taps / 2) / taps) as u8;
                }
                output[at + 3] = 255;
                let remove = base + position.saturating_sub(radius) * stride;
                let add = base + (position + radius + 1).min(length - 1) * stride;
                for c in 0..3 {
                    sums[c] += input[add + c] as i32 - input[remove + c] as i32;
                }
            }
        }
    }

    #[test]
    fn fast_passes_match_the_plain_definition() {
        for (width, height) in [(1, 1), (1, 7), (9, 1), (5, 3), (64, 37)] {
            let mut seed = 7u32;
            let input = (0..width * height * 4)
                .map(|i| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    if i % 11 < 4 {
                        255
                    } else {
                        (seed >> 16) as u8
                    }
                })
                .collect::<Vec<_>>();
            for radius in 1..=14 {
                let mut fast = vec![0; input.len()];
                let mut plain = fast.clone();
                box_pass(&input, &mut fast, width, height, radius);
                reference_pass(&input, &mut plain, width, height, radius, true);
                assert!(fast == plain, "{width}x{height} r{radius} down");
                // Turned, blurred and turned back is the pass across.
                let mut turned = vec![0; input.len()];
                transpose(&input, &mut turned, width, height);
                box_pass(&turned, &mut fast, height, width, radius);
                transpose(&fast, &mut turned, height, width);
                reference_pass(&input, &mut plain, width, height, radius, false);
                assert!(turned == plain, "{width}x{height} r{radius} across");
            }
        }
        for taps in (3..=29usize).step_by(2) {
            let average = Average::new(taps);
            for sum in 0..=taps * 255 {
                assert_eq!(average.of(sum as u16) as usize, (sum + taps / 2) / taps);
            }
        }
    }

    #[test]
    #[ignore = "timing"]
    fn frame_cost() {
        let (width, height) = (503, 324);
        let mut frame = (0..width * height * 4)
            .map(|i| (i * 31) as u8)
            .collect::<Vec<u8>>();
        let mut scratch = Vec::new();
        let start = std::time::Instant::now();
        for _ in 0..200 {
            blur_opaque_bgra(&mut frame, &mut scratch, width, height, 30).unwrap();
        }
        eprintln!("fast {:?}", start.elapsed() / 200);
        let start = std::time::Instant::now();
        for _ in 0..200 {
            for _ in 0..3 {
                reference_pass(&frame, &mut scratch, width, height, 10, false);
                reference_pass(&scratch, &mut frame, width, height, 10, true);
            }
        }
        eprintln!("plain {:?}", start.elapsed() / 200);
    }

    #[test]
    fn displayed_radius_is_once_rounded_physical_pixels() {
        assert_eq!(physical_radius_from_percent(0.0), Ok(0));
        assert_eq!(physical_radius_from_percent(1.0), Ok(0));
        assert_eq!(physical_radius_from_percent(2.5), Ok(1));
        assert_eq!(physical_radius_from_percent(50.0), Ok(20));
        assert_eq!(physical_radius_from_percent(100.0), Ok(40));
        assert_eq!(
            physical_radius_from_percent(f32::NAN),
            Err(BlurError::InvalidRadius)
        );
    }

    #[test]
    fn native_one_pixel_blur_cannot_spread_thirty_pixels() {
        let (width, height) = (81, 3);
        let mut pixels = vec![0; width * height * 4];
        for y in 0..height {
            for x in 0..width {
                let at = (y * width + x) * 4;
                let grey = if x >= 40 { 255 } else { 0 };
                pixels[at..at + 4].copy_from_slice(&[grey, grey, grey, 255]);
            }
        }
        let mut scratch = Vec::new();
        blur_opaque_bgra(&mut pixels, &mut scratch, width, height, 1).unwrap();
        for x in 0..39 {
            assert_eq!(pixels[x * 4], 0);
        }
        assert_eq!(pixels[39 * 4], 85);
        assert_eq!(pixels[40 * 4], 170);
        for x in 41..width {
            assert_eq!(pixels[x * 4], 255);
        }
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn native_support_never_exceeds_requested_radius_and_alpha_is_separate() {
        for radius in [0, 1, 2, 8, 20, 40] {
            let mut pixels = vec![0u8; 161 * 4];
            for (x, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let grey = if x >= 80 { 255 } else { 0 };
                p.copy_from_slice(&[grey, grey, grey, 255]);
            }
            blur_opaque_bgra(&mut pixels, &mut Vec::new(), 161, 1, radius).unwrap();
            assert!(pixels
                .as_chunks::<4>()
                .0
                .iter()
                .take(80 - radius)
                .all(|p| p[0] == 0));
            assert!(pixels
                .as_chunks::<4>()
                .0
                .iter()
                .skip(80 + radius)
                .all(|p| p[0] == 255));
            let original = pixels.clone();
            apply_surface_alpha(&mut pixels, 0.2).unwrap();
            for (a, b) in pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(original.as_chunks::<4>().0.iter())
            {
                assert_eq!(&a[..3], &b[..3]);
            }
        }
    }

    #[test]
    fn radius_zero_is_an_exact_copy() {
        let source = [12, 34, 56, 255, 90, 100, 110, 255];
        let mut output = [0; 8];
        gaussian_blur_rgba(&source, &mut output, 2, 1, 0.0).unwrap();
        assert_eq!(source, output);
    }

    #[test]
    fn radius_changes_kernel_and_spreads_impulse() {
        let narrow = gaussian_kernel(2.0).unwrap();
        let wide = gaussian_kernel(8.0).unwrap();
        assert!(wide.len() > narrow.len());
        assert!(wide[wide.len() / 2] < narrow[narrow.len() / 2]);

        let mut source = vec![0; 17 * 4];
        source[8 * 4..8 * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
        let mut small = vec![0; source.len()];
        let mut large = vec![0; source.len()];
        gaussian_blur_rgba(&source, &mut small, 17, 1, 2.0).unwrap();
        gaussian_blur_rgba(&source, &mut large, 17, 1, 8.0).unwrap();
        assert!(small[8 * 4 + 3] > large[8 * 4 + 3]);
        assert!(large[3] > small[3]);
    }

    #[test]
    fn premultiplied_alpha_avoids_hidden_rgb_halo() {
        let source = [255, 0, 0, 0, 0, 0, 255, 255, 255, 0, 0, 0];
        let mut output = [0; 12];
        gaussian_blur_rgba(&source, &mut output, 3, 1, 1.0).unwrap();
        // Transparent red samples do not tint the opaque blue pixel.
        assert!(output[4] < 30);
        assert!(output[6] > 180);
        assert!(output[7] > 180);
    }

    #[test]
    fn opaque_edge_blur_changes_colour_without_changing_alpha() {
        let mut source = vec![0; 33 * 4];
        for (index, pixel) in source.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let grey = if index < 16 { 0 } else { 255 };
            pixel.copy_from_slice(&[grey, grey, grey, 255]);
        }
        let mut small = vec![0; source.len()];
        let mut large = vec![0; source.len()];
        gaussian_blur_rgba(&source, &mut small, 33, 1, 2.0).unwrap();
        gaussian_blur_rgba(&source, &mut large, 33, 1, 8.0).unwrap();
        assert_eq!(small[12 * 4], 0);
        assert!(large[12 * 4] > 0);
        assert!(small.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
        assert!(large.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn opacity_is_independent_from_radius() {
        let source = [30, 70, 120, 255, 200, 20, 80, 255];
        let mut a = [0; 8];
        let mut b = [0; 8];
        gaussian_blur_rgba(&source, &mut a, 2, 1, 2.0).unwrap();
        gaussian_blur_rgba(&source, &mut b, 2, 1, 2.0).unwrap();
        apply_surface_alpha(&mut a, 0.2).unwrap();
        apply_surface_alpha(&mut b, 0.8).unwrap();
        assert_eq!(&a[..3], &b[..3]);
        assert_eq!(&a[4..7], &b[4..7]);
        assert!(a[3] < b[3]);
    }

    #[test]
    fn validates_input() {
        let mut output = [0; 4];
        assert_eq!(
            gaussian_blur_rgba(&[0; 4], &mut output, 0, 1, 2.0),
            Err(BlurError::InvalidDimensions)
        );
        assert_eq!(
            gaussian_blur_rgba(&[0; 4], &mut output, 1, 1, f32::NAN),
            Err(BlurError::InvalidRadius)
        );
    }
}
