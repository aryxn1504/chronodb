use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// FNV-1a 32-bit checksum for WAL corruption detection.
fn fnv1a_32(data: &str) -> u32 {
    let mut hash: u32 = 0x811c9dc5;
    for b in data.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x01000193);
    }
    hash
}

/// Simple LRU cache in front of the B-Tree index to model buffer-pool hits/misses.
pub struct LruCache {
    cap: usize,
    order: VecDeque<String>,
    pub hits: usize,
    pub misses: usize,
}

impl LruCache {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    pub fn access(&mut self, key: &str, found_in_cache: bool) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(key.to_string());
            if found_in_cache {
                self.hits += 1;
            }
        } else {
            self.misses += 1;
            if self.order.len() >= self.cap {
                self.order.pop_front();
            }
            self.order.push_back(key.to_string());
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.order.iter().any(|k| k == key)
    }
}

/// Embedded key-value storage engine with B-Tree index, checksummed append-only WAL, and crash recovery.
pub struct ChronoDB {
    wal_path: PathBuf,
    index: BTreeMap<String, String>,
    pub cache: LruCache,
    pub recovered_records: usize,
    pub corrupted_skipped: usize,
}

impl ChronoDB {
    pub fn open<P: AsRef<Path>>(wal_path: P, cache_cap: usize) -> std::io::Result<Self> {
        let path = wal_path.as_ref().to_path_buf();
        let mut index = BTreeMap::new();
        let mut recovered = 0usize;
        let mut corrupted = 0usize;

        if path.exists() {
            let file = File::open(&path)?;
            for line in BufReader::new(file).lines() {
                let line = match line {
                    Ok(l) => l,
                    Err(_) => {
                        corrupted += 1;
                        continue;
                    }
                };
                if line.trim().is_empty() {
                    continue;
                }
                // Format: CHECKSUM|OP|KEY|VALUE
                let mut parts = line.splitn(2, '|');
                let (chk_str, payload) = match (parts.next(), parts.next()) {
                    (Some(c), Some(p)) => (c, p),
                    _ => {
                        corrupted += 1;
                        continue;
                    }
                };
                let parsed_chk = match u32::from_str_radix(chk_str, 16) {
                    Ok(v) => v,
                    Err(_) => {
                        corrupted += 1;
                        continue;
                    }
                };
                if fnv1a_32(payload) != parsed_chk {
                    corrupted += 1;
                    continue;
                }
                let fields: Vec<&str> = payload.splitn(3, '|').collect();
                match fields.as_slice() {
                    ["PUT", k, v] => {
                        index.insert((*k).to_string(), (*v).to_string());
                        recovered += 1;
                    }
                    ["DEL", k, _] => {
                        index.remove(*k);
                        recovered += 1;
                    }
                    _ => corrupted += 1,
                }
            }
        }

        Ok(Self {
            wal_path: path,
            index,
            cache: LruCache::new(cache_cap),
            recovered_records: recovered,
            corrupted_skipped: corrupted,
        })
    }

    fn append_wal(&self, payload: &str) -> std::io::Result<()> {
        let mut file = OpenOptions::new().create(true).append(true).open(&self.wal_path)?;
        let chk = fnv1a_32(payload);
        writeln!(file, "{:08x}|{}", chk, payload)?;
        file.sync_all()?;
        Ok(())
    }

    pub fn put(&mut self, key: &str, value: &str) -> std::io::Result<()> {
        let payload = format!("PUT|{}|{}", key, value);
        self.append_wal(&payload)?;
        self.index.insert(key.to_string(), value.to_string());
        self.cache.access(key, false);
        Ok(())
    }

    pub fn delete(&mut self, key: &str) -> std::io::Result<()> {
        let payload = format!("DEL|{}|", key);
        self.append_wal(&payload)?;
        self.index.remove(key);
        Ok(())
    }

    pub fn get(&mut self, key: &str) -> Option<&str> {
        let hit = self.cache.contains(key);
        self.cache.access(key, hit);
        self.index.get(key).map(|s| s.as_str())
    }

    pub fn range_scan(&self, start: &str, end: &str) -> Vec<(String, String)> {
        self.index
            .range(start.to_string()..=end.to_string())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_wal_crash_recovery_and_corrupt_tail_skip() {
        let path = std::env::temp_dir().join("chronodb_test_crash.wal");
        let _ = fs::remove_file(&path);

        {
            let mut db = ChronoDB::open(&path, 2).unwrap();
            db.put("k1", "alpha").unwrap();
            db.put("k2", "beta").unwrap();
            db.put("k3", "gamma").unwrap();
            db.delete("k2").unwrap();
            assert_eq!(db.get("k3"), Some("gamma"));
            assert_eq!(db.get("k3"), Some("gamma")); // LRU hit
            assert!(db.cache.hits >= 1);
            // Simulate hard crash: drop without checkpoint
        }

        // Simulate torn/corrupt write appended at WAL tail
        {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(f, "deadbeef|PUT|k9|partial_corrupt").unwrap();
        }

        // Reboot and verify zero committed data lost + corrupt tail skipped
        let mut db2 = ChronoDB::open(&path, 4).unwrap();
        assert_eq!(db2.recovered_records, 4);
        assert_eq!(db2.corrupted_skipped, 1);
        assert_eq!(db2.get("k1"), Some("alpha"));
        assert_eq!(db2.get("k2"), None);
        assert_eq!(db2.get("k3"), Some("gamma"));
        assert_eq!(db2.get("k9"), None);
        assert_eq!(db2.range_scan("k1", "k3").len(), 2);

        let _ = fs::remove_file(&path);
    }
}
