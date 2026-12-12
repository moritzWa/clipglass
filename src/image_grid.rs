//! A bounded page of thumbnails, ordered down columns rather than across rows.
pub const COLUMNS: usize = 6;
pub const ROWS: usize = 5;
pub const PAGE: usize = COLUMNS * ROWS;

pub fn page_start(selected: usize) -> usize {
    selected / PAGE * PAGE
}

pub fn position(slot: usize) -> (usize, usize) {
    (slot / ROWS, slot % ROWS)
}

/// Horizontal movement retains the row, including across page boundaries.
/// An incomplete final column clamps to its last existing image.
pub fn horizontal(selected: usize, right: bool, count: usize) -> usize {
    if count == 0 { return 0; }
    if right { (selected + ROWS).min(count - 1) }
    else { selected.saturating_sub(ROWS) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn down_fills_columns_then_advances_pages() {
        assert_eq!(position(0), (0, 0));
        assert_eq!(position(4), (0, 4));
        assert_eq!(position(5), (1, 0));
        assert_eq!(position(29), (5, 4));
        assert_eq!(page_start(29), 0);
        assert_eq!(page_start(30), 30);
        assert_eq!(position(30 % PAGE), (0, 0));
        assert_eq!(page_start(240), 240);
    }
    #[test]
    fn sideways_keeps_row_and_handles_partial_pages() {
        assert_eq!(horizontal(3, true, 100), 8);
        assert_eq!(horizontal(8, false, 100), 3);
        assert_eq!(horizontal(29, true, 100), 34);
        assert_eq!(horizontal(0, false, 100), 0);
        assert_eq!(horizontal(31, true, 33), 32);
        assert_eq!(horizontal(0, true, 0), 0);
    }
}
