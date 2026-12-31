# ChronoDB — Embedded B-Tree & Checksummed WAL Storage Engine in Rust

A zero-dependency **Rust** embedded database engine implementing a **B-Tree ordered index (`BTreeMap` range scans)**, **FNV-1a checksummed append-only Write-Ahead Log (`sync_all`)**, **LRU buffer pool cache**, and **crash recovery** that skips torn/corrupted tail writes while preserving 100% of committed records.

```bash
cargo test --release
cargo run --release
```
