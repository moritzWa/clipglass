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

/// Footer line. While a query is active it says the grid is filtered by text,
/// so a short list is not mistaken for missing images. Returns the text and
/// the UTF-16 spans of matching words inside the trailing snippet.
pub fn caption(query: &str, start: usize, shown: usize, details: &str, excerpt: Option<&str>) -> (String, Vec<(usize, usize)>) {
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if shown == 0 {
        let text = if query.is_empty() { "No images".to_string() } else { format!("No images contain \"{query}\" · clear the search to see every image") };
        return (text, Vec::new());
    }
    let mut text = if query.is_empty() { String::new() } else { format!("Text matches for \"{query}\" · ") };
    text.push_str(&format!("{}–{}    {}", start + 1, shown, details));
    let mut spans = Vec::new();
    if !query.is_empty() {
        if let Some(excerpt) = excerpt {
            let (snippet, found) = crate::store::excerpt_spans(excerpt);
            if !snippet.trim().is_empty() {
                text.push_str("    ");
                let offset = text.encode_utf16().count();
                text.push_str(&snippet);
                spans = found.into_iter().map(|(s, l)| (s + offset, l)).collect();
            }
        }
    }
    (text, spans)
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
    fn footer_explains_text_filtering_and_marks_the_matching_words() {
        let (plain, spans) = caption("", 0, 30, "a.png · Chrome", None);
        assert_eq!(plain, "1–30    a.png · Chrome");
        assert!(spans.is_empty());
        let marked = "see the \u{1}image\u{2} grid";
        let (text, spans) = caption(" image ", 30, 41, "a.png · Chrome", Some(marked));
        assert_eq!(text, "Text matches for \"image\" · 31–41    a.png · Chrome    see the image grid");
        let (start, len) = spans[0];
        let utf16: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(String::from_utf16(&utf16[start..start + len]).unwrap(), "image");
        assert_eq!(caption("zzz", 0, 0, "", None).0, "No images contain \"zzz\" · clear the search to see every image");
        assert_eq!(caption("", 0, 0, "", None).0, "No images");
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
