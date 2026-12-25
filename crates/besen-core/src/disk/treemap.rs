//! Squarified treemap after Bruls, Huizing and van Wijk (2000): areas proportional to the values,
//! tiles as close to squares as possible.

/// Position and size as a share of the whole area, 0.0 to 1.0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tile {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Arranges `values`, which should be sorted from large to small. One tile per value; a value of
/// zero gets an empty tile. `aspect` is width divided by height of the area.
pub fn squarify(values: &[u64], aspect: f64) -> Vec<Tile> {
    let sum: f64 = values.iter().map(|&v| v as f64).sum();
    let mut tiles = vec![Tile::default(); values.len()];
    if sum <= 0.0 || !aspect.is_finite() || aspect <= 0.0 {
        return tiles;
    }
    // Works on an area of `aspect` times 1.
    let areas: Vec<f64> = values.iter().map(|&v| v as f64 / sum * aspect).collect();
    let (mut x, mut y, mut width, mut height) = (0.0, 0.0, aspect, 1.0);
    let mut start = 0;
    while start < areas.len() {
        let side = f64::min(width, height);
        let mut end = start + 1;
        let mut row = areas[start];
        while end < areas.len() {
            let longer = row + areas[end];
            // `areas[start]` is the largest one of the row.
            if worst(areas[start], areas[end], longer, side)
                > worst(areas[start], areas[end - 1], row, side)
            {
                break;
            }
            row = longer;
            end += 1;
        }
        if row <= 0.0 || side <= 0.0 {
            break;
        }
        // The last row takes what is left, so that rounding leaves no gap.
        let last = end == areas.len();
        let upright = width >= height;
        let thickness = match (last, upright) {
            (true, true) => width,
            (true, false) => height,
            (false, _) => row / side,
        };
        let mut offset = 0.0;
        for i in start..end {
            let length = areas[i] / row * side;
            let (tx, ty, tw, th) = if upright {
                (x, y + offset, thickness, length)
            } else {
                (x + offset, y, length, thickness)
            };
            tiles[i] = Tile {
                x: tx / aspect,
                y: ty,
                width: tw / aspect,
                height: th,
            };
            offset += length;
        }
        if upright {
            x += thickness;
            width = f64::max(width - thickness, 0.0);
        } else {
            y += thickness;
            height = f64::max(height - thickness, 0.0);
        }
        start = end;
    }
    tiles
}

/// The highest aspect ratio in a row with the total area `sum` along `side`.
fn worst(largest: f64, smallest: f64, sum: f64, side: f64) -> f64 {
    if smallest <= 0.0 {
        return f64::INFINITY;
    }
    let (side, sum) = (side * side, sum * sum);
    f64::max(side * largest / sum, sum / (side * smallest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn matches_the_example_of_the_paper() {
        // Areas 6, 6, 4, 3, 2, 2, 1 in a rectangle of 6 by 4: the first two share the left half.
        let tiles = squarify(&[6, 6, 4, 3, 2, 2, 1], 1.5);
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
        close(tiles[0].width, 0.5);
        close(tiles[0].height, 0.5);
        close(tiles[1].y, 0.5);
        close(tiles[2].x, 0.5);
        close(tiles[2].width, 4.0 / 7.0 * 0.5);
        close(tiles[3].width, 3.0 / 7.0 * 0.5);
    }

    #[test]
    fn nothing_and_zero_need_no_space() {
        assert!(squarify(&[], 2.0).is_empty());
        assert_eq!(squarify(&[0, 0], 2.0), [Tile::default(); 2]);
        let tiles = squarify(&[5, 0], 2.0);
        assert_eq!((tiles[0].width, tiles[0].height), (1.0, 1.0));
        assert_eq!(tiles[1], Tile::default());
    }

    proptest! {
        #[test]
        fn tiles_fill_the_area_without_overlap(
            mut values in prop::collection::vec(1u64..1_000_000_000_000, 1..40),
            aspect in 0.2f64..8.0,
        ) {
            values.sort_unstable_by(|a, b| b.cmp(a));
            let sum: f64 = values.iter().map(|&v| v as f64).sum();
            let tiles = squarify(&values, aspect);
            for (tile, &value) in tiles.iter().zip(&values) {
                prop_assert!((tile.width * tile.height - value as f64 / sum).abs() < 1e-6);
                prop_assert!(tile.x >= 0.0 && tile.y >= 0.0);
                prop_assert!(tile.x + tile.width < 1.0 + 1e-6);
                prop_assert!(tile.y + tile.height < 1.0 + 1e-6);
            }
            for (i, a) in tiles.iter().enumerate() {
                for b in &tiles[i + 1..] {
                    let w = f64::min(a.x + a.width, b.x + b.width) - f64::max(a.x, b.x);
                    let h = f64::min(a.y + a.height, b.y + b.height) - f64::max(a.y, b.y);
                    prop_assert!(w < 1e-6 || h < 1e-6);
                }
            }
        }
    }
}
