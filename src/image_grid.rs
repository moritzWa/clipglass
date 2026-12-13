//! A bounded page of thumbnails, ordered down columns rather than across rows.
pub const COLUMNS: usize = 6;
pub const ROWS: usize = 5;
pub const PAGE: usize = COLUMNS * ROWS;

pub fn details(title: &str, source: &str, unavailable: bool) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let stem = std::path::Path::new(&title).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let name = if title.is_empty() || (stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit())) { "Image" } else { &title };
    let app = if source.trim().is_empty() { "Unknown app" } else { source };
    format!("{name} · {app}{}", if unavailable { " · Image unavailable" } else { "" })
}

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
    fn footer_shows_image_name_and_app_without_shortcut_hints() {
        assert_eq!(details("photo.png", "Beeper", false), "photo.png · Beeper");
        assert_eq!(details(&format!("{}.png", "a".repeat(64)), "Chrome", false), "Image · Chrome");
        assert_eq!(details("photo.png", "", true), "photo.png · Unknown app · Image unavailable");
    }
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
