// Linear color spaces a host hands the plate in, and the conversions between them and the rig's working space (render.colorspace).
// The matrices are those of the plate reader, lensed_pack::plate::conversion_matrix: primaries to primaries with a Bradford adaptation between white points.
// Every space here is linear, so layers convert by one 3 by 3 matrix and stay additive.

use lensed_core::WorkingSpace;

// A linear input color space, named by its primaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Rec709,
    Acescg,
    Aces2065,
}

impl Space {
    fn primaries(self) -> &'static str {
        match self {
            Space::Rec709 => "rec709",
            Space::Acescg => "acescg",
            Space::Aces2065 => "aces2065-1",
        }
    }
}

impl From<WorkingSpace> for Space {
    fn from(w: WorkingSpace) -> Space {
        match w {
            WorkingSpace::Rec709 => Space::Rec709,
            WorkingSpace::Acescg => Space::Acescg,
        }
    }
}

// The matrix that takes RGB in `from` to RGB in `to`, row major, or None when the two are the same space.
pub fn conversion(from: Space, to: Space) -> Option<[f32; 9]> {
    if from == to {
        return None;
    }
    let m = lensed_pack::plate::conversion_matrix(from.primaries(), to.primaries()).expect("known primaries");
    Some([m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]].map(|v| v as f32))
}

// Applies a conversion to interleaved RGB values in place.
pub fn apply(m: Option<&[f32; 9]>, rgb: &mut [f32]) {
    let Some(m) = m else { return };
    for px in rgb.as_chunks_mut::<3>().0 {
        let (r, g, b) = (px[0], px[1], px[2]);
        px[0] = m[0] * r + m[1] * g + m[2] * b;
        px[1] = m[3] * r + m[4] * g + m[5] * b;
        px[2] = m[6] * r + m[7] * g + m[8] * b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_is_identity() {
        for s in [Space::Acescg, Space::Aces2065] {
            let there = conversion(Space::Rec709, s).unwrap();
            let back = conversion(s, Space::Rec709).unwrap();
            let mut rgb = vec![0.25f32, 1.5, 3.0];
            apply(Some(&there), &mut rgb);
            apply(Some(&back), &mut rgb);
            for (v, w) in rgb.iter().zip([0.25f32, 1.5, 3.0]) {
                assert!((v - w).abs() < 1e-5, "{v} {w}");
            }
        }
    }

    #[test]
    fn white_maps_to_white() {
        let m = conversion(Space::Acescg, Space::Rec709).unwrap();
        let mut rgb = vec![1.0f32, 1.0, 1.0];
        apply(Some(&m), &mut rgb);
        for v in rgb {
            assert!((v - 1.0).abs() < 1e-5);
        }
    }
}
