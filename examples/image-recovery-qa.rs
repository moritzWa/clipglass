//! VM-only checks with a real affected screenshot, never a user's live history.
#[path = "../src/links.rs"] mod links;
#[path = "../src/ocr.rs"] mod ocr;
#[path = "../src/store.rs"] mod store;
#[path = "../src/thumbnails.rs"] mod thumbnails;

fn main() {
    assert_eq!(std::env::var("CLIP_VM_TEST").as_deref(), Ok("1"));
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.to_string_lossy().contains("clipgrid-qa"));
    let input = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let bytes = std::fs::read(input).unwrap();
    let name = "2026-12-12_16-48-06.png";
    let shots = home.join("Shots");
    let draft_dir = home.join("Library/Application Support/BeeperTexts/draft_attachments/test");
    std::fs::create_dir_all(&shots).unwrap();
    std::fs::create_dir_all(&draft_dir).unwrap();
    let original = shots.join(name);
    let draft = draft_dir.join(name);
    std::fs::write(&original, &bytes).unwrap();
    std::fs::write(&draft, &bytes).unwrap();
    let mut store = store::Store::open().unwrap();
    assert!(store.insert_file(&draft, Some("Beeper")));
    let id = store.recent(1)[0].id.clone();
    // Simulate the historical file-only record, before backups existed.
    let db = rusqlite::Connection::open(store::data_dir().join("history.db")).unwrap();
    db.execute("DELETE FROM parts WHERE entry_id=?1 AND kind='file_snapshot'", [&id]).unwrap();
    std::fs::remove_file(&draft).unwrap();
    assert_eq!(store.thumbnail_path(&id), Some(original.clone()));
    assert_eq!(store.preview(&id).unwrap().file_path, Some(original.clone()));
    assert!(thumbnails::decode(&original).is_some());
    println!("PASS: the affected historical Beeper screenshot resolves and decodes from Shots");

    let temporary = home.join("volatile.png");
    std::fs::write(&temporary, &bytes).unwrap();
    assert!(store.insert_file(&temporary, Some("Beeper")));
    let fresh = store.recent(1)[0].id.clone();
    std::fs::remove_file(&temporary).unwrap();
    let retained = store.thumbnail_path(&fresh).unwrap();
    assert_eq!(std::fs::read(&retained).unwrap(), bytes);
    assert_eq!(retained.file_name().unwrap(), "volatile.png");
    assert!(thumbnails::decode(&retained).is_some());
    let preview = store.preview(&fresh).unwrap();
    assert_eq!(preview.kind, "file");
    assert_eq!(preview.file_path, Some(retained));
    println!("PASS: a deleted new attachment retains decodable exact bytes and its filename/file paste type");
}
