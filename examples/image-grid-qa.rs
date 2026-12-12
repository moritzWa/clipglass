//! Seed and benchmark an isolated VM history using real PNG fixtures.
#[path = "../src/links.rs"] mod links;
#[path = "../src/ocr.rs"] mod ocr;
#[path = "../src/store.rs"] mod store;
#[path = "../src/thumbnails.rs"] mod thumbnails;

fn main() {
    assert_eq!(std::env::var("CLIP_VM_TEST").as_deref(), Ok("1"));
    let directory = std::path::PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    let mut store = store::Store::open().unwrap();
    for i in 1..=243 {
        assert!(store.insert_file(&directory.join(format!("grid-{i:03}.png")), Some("Grid QA")));
    }
    for limit in [60, 210, 270] {
        let mut timings = Vec::new();
        for _ in 0..100 {
            let start = std::time::Instant::now();
            let hits = store.filtered("", limit, Some("image"));
            assert_eq!(hits.len(), limit.min(243));
            timings.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        timings.sort_by(f64::total_cmp);
        println!("{limit} image rows, query p95 {:.3} ms", timings[94]);
    }
    assert_eq!(store.filtered("grid-002", 60, Some("image")).len(), 1);
}
