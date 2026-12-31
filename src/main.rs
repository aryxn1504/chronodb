use chronodb::ChronoDB;
use std::fs;
use std::time::Instant;

fn main() {
    let wal = std::env::temp_dir().join("chronodb_demo.wal");
    let _ = fs::remove_file(&wal);

    let mut db = ChronoDB::open(&wal, 64).expect("open db");
    let t0 = Instant::now();
    for i in 0..500 {
        db.put(&format!("user:{:04}", i), &format!("role_{}", i % 4)).expect("put");
    }
    let write_ms = t0.elapsed().as_secs_f64() * 1000.0;
    db.delete("user:0002").expect("del");
    drop(db);

    let mut db2 = ChronoDB::open(&wal, 64).expect("recover db");
    let recovered = db2.recovered_records;
    let skipped = db2.corrupted_skipped;
    let scan_len = db2.range_scan("user:0000", "user:0005").len();
    let deleted_absent = db2.get("user:0002").is_none();
    println!(
        "{{\"writes\":500,\"write_ms\":{:.2},\"recovered_records\":{},\"corrupted_skipped\":{},\"range_scan_count\":{},\"deleted_absent\":{}}}",
        write_ms,
        recovered,
        skipped,
        scan_len,
        deleted_absent,
    );
    let _ = fs::remove_file(&wal);
}
