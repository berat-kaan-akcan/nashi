//! Finds the highest-quality encode that fits a size, by measuring real outputs.
//! Same steps as upstream's `TargetSizeSearch`.

use crate::events::JobResult;

/// Below this quality block artifacts dominate; fewer pixels keep more detail.
const QUALITY_FLOOR: u32 = 30;
/// Tried in order once the quality alone cannot reach the size.
const SCALES: [f64; 13] = [
    1.0, 0.85, 0.7, 0.55, 0.4, 0.3, 0.2, 0.12, 0.08, 0.05, 0.03, 0.02, 0.01,
];

/// Calls `encode(quality, scale)`, which returns the size it wrote, until a scale
/// has an attempt within `target`, and then looks for the best quality at that
/// scale. False when nothing fits. The caller keeps the best fitting attempt.
pub fn search(
    target: u64,
    start_quality: u32,
    lossy: bool,
    allow_resize: bool,
    mut encode: impl FnMut(u32, f64) -> JobResult<u64>,
) -> JobResult<bool> {
    let top = start_quality.clamp(1, 100);
    let scales = if allow_resize {
        &SCALES[..]
    } else {
        &SCALES[..1]
    };
    for &scale in scales {
        if encode(top, scale)? <= target {
            return Ok(true);
        }
        if !lossy {
            continue;
        }
        let (mut low, mut high) = (QUALITY_FLOOR.min(top), top - 1);
        let mut fits = false;
        while low <= high {
            let middle = low + (high - low).div_ceil(2);
            if encode(middle, scale)? <= target {
                fits = true;
                low = middle + 1;
            } else {
                high = middle - 1;
            }
        }
        if fits {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a search where `size(quality, scale)` is the encoded size, and
    /// returns the attempts.
    fn attempts(
        target: u64,
        start: u32,
        lossy: bool,
        resize: bool,
        size: impl Fn(u32, f64) -> u64,
    ) -> (bool, Vec<(u32, f64)>) {
        let mut seen = Vec::new();
        let found = search(target, start, lossy, resize, |q, s| {
            seen.push((q, s));
            Ok(size(q, s))
        })
        .unwrap();
        (found, seen)
    }

    #[test]
    fn finds_the_highest_quality_that_fits() {
        let size = |q: u32, _: f64| u64::from(q) * 10;
        let (found, seen) = attempts(615, 82, true, true, size);
        assert!(found);
        let best = seen.iter().filter(|(q, s)| size(*q, *s) <= 615);
        assert_eq!(best.map(|(q, _)| *q).max(), Some(61));
        assert!(seen.len() <= 8, "{seen:?}");
        assert!(seen.iter().all(|(_, s)| *s == 1.0));
    }

    #[test]
    fn resizes_only_below_the_quality_floor_and_when_allowed() {
        let size = |q: u32, s: f64| (f64::from(q) * 10.0 * s * s) as u64;
        let (found, seen) = attempts(250, 82, true, true, size);
        assert!(found);
        assert!(seen.iter().all(|(q, _)| *q >= QUALITY_FLOOR));
        assert_eq!(seen.last().unwrap().1, 0.85);
        let (found, seen) = attempts(250, 82, true, false, size);
        assert!(!found);
        assert!(seen.iter().all(|(_, s)| *s == 1.0));
    }

    #[test]
    fn lossless_formats_only_resize() {
        let (found, seen) = attempts(500, 82, false, true, |_, s| (1000.0 * s) as u64);
        assert!(found);
        assert_eq!(
            seen,
            [(82, 1.0), (82, 0.85), (82, 0.7), (82, 0.55), (82, 0.4)]
        );
    }

    #[test]
    fn the_lowest_starting_quality_does_not_underflow() {
        let (found, seen) = attempts(1, 1, true, false, |_, _| 10);
        assert!(!found);
        assert_eq!(seen, [(1, 1.0)]);
        let (_, seen) = attempts(1, 10, true, false, |_, _| 10);
        assert_eq!(seen, [(10, 1.0)]);
    }
}
