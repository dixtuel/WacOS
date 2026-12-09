pub const LABEL: f32 = 20.0;
pub const GAP: f32 = 12.0;
pub const HEAD: f32 = 30.0;

pub struct Grid {
    pub columns: usize,
    pub width: f32,
    pub height: f32,
}

impl Grid {
    pub fn new(width: f32) -> Self {
        let width = width.max(1.0);
        let columns = ((width + GAP) / (104.0 + GAP)).floor().max(1.0) as usize;
        let width = (width - (columns - 1) as f32 * GAP) / columns as f32;
        Self { columns, width, height: width * 64.0 / 104.0 }
    }

    pub fn total_height(&self, count: usize) -> f32 {
        HEAD + count.div_ceil(self.columns) as f32 * (self.height + LABEL + GAP) + 10.0
    }

    pub fn item_at(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        if x < 0.0 || y < HEAD {
            return None;
        }
        let y = y - HEAD;
        let column = (x / (self.width + GAP)).floor() as usize;
        let row = (y / (self.height + LABEL + GAP)).floor() as usize;
        if column >= self.columns || x % (self.width + GAP) >= self.width
            || y % (self.height + LABEL + GAP) >= self.height + LABEL {
            return None;
        }
        let index = row * self.columns + column;
        (index < count).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_second_row_is_inside_click_area() {
        let grid = Grid::new(430.0);
        assert_eq!(grid.columns, 3);
        let y = HEAD + grid.height + LABEL + GAP + 1.0;
        assert_eq!(grid.item_at(1.0, y, 4), Some(3));
        assert!(y + grid.height < grid.total_height(4));
    }

    #[test]
    fn expanded_last_row_fits_at_every_width() {
        for width in [80.0, 330.0, 430.0, 452.0, 700.0] {
            for count in [1, 4, 5, 22] {
                let grid = Grid::new(width);
                let index = count - 1;
                let x = (index % grid.columns) as f32 * (grid.width + GAP);
                let y = HEAD + (index / grid.columns) as f32 * (grid.height + LABEL + GAP);
                assert_eq!(grid.item_at(x + 1.0, y + 1.0, count), Some(index));
                assert!(y + grid.height + LABEL < grid.total_height(count));
            }
        }
    }

    #[test]
    fn gaps_and_unused_cells_do_not_select_wallpapers() {
        let grid = Grid::new(452.0);
        assert_eq!(grid.item_at(grid.width + 1.0, HEAD + 1.0, 4), None);
        assert_eq!(grid.item_at(1.0, HEAD + grid.height + LABEL + 1.0, 4), None);
        assert_eq!(grid.item_at(1.0, HEAD - 1.0, 4), None);
        assert_eq!(grid.item_at(grid.width + GAP + 1.0, HEAD + 1.0, 1), None);
    }
}
