//! Photo-blob measurement for the SQLCipher vault (#171, ADR-024 D-04).
//!
//! One measurement per process so peak RSS is attributable:
//!
//! ```text
//! photo_blob_probe <dir> <keyed|plain> <write|baseline|read-whole|read-stream> <size_mib> [count]
//! ```
//!
//! `write` creates a fresh database `<dir>/<backend>-<size>.db` and inserts
//! `count` incompressible photos, one transaction each, then checkpoints. The
//! read modes reopen that file. `baseline` opens it and touches no blobs, giving
//! the matched RSS to subtract. Output is one JSON line. `plain` is the same
//! SQLCipher build with no key, to isolate the cost of encryption.
//! Driven by `apple/scripts/photo-blob-probe.sh`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use fond_store::{DbKey, FondDb};
use rusqlite::{MAIN_DB, params};

const CHUNK: usize = 64 * 1024;
const WARM_PASSES: usize = 3;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!(
            "usage: {} <dir> <keyed|plain> <mode> <size_mib> [count]",
            args[0]
        );
        std::process::exit(2);
    }
    let dir = PathBuf::from(&args[1]);
    let backend = args[2].as_str();
    let mode = args[3].as_str();
    let size_mib: usize = args[4].parse().expect("size_mib");
    let count: usize = args.get(5).map_or(20, |c| c.parse().expect("count"));
    let path = dir.join(format!("{backend}-{size_mib}.db"));

    // Numbers only count if they come from the shipped provider.
    let provider = fond_store::probe_engine()
        .expect("probe engine")
        .cipher_provider
        .expect("SQLCipher must be linked");
    if cfg!(target_vendor = "apple") {
        assert_eq!(
            provider, "commoncrypto",
            "rebuild after sourcing sqlcipher-env.sh"
        );
    }

    let report = match mode {
        "write" => write(&path, backend, size_mib * 1024 * 1024, count),
        "baseline" => baseline(&path, backend),
        "read-whole" => read(&path, backend, false),
        "read-stream" => read(&path, backend, true),
        other => panic!("unknown mode {other}"),
    };
    println!(
        "{{\"provider\":\"{provider}\",\"backend\":\"{backend}\",\"mode\":\"{mode}\",\"size_mib\":{size_mib},{report},\"peak_rss_mib\":{:.1}}}",
        peak_rss_mib()
    );
}

fn open(path: &Path, backend: &str) -> FondDb {
    match backend {
        // A fixed key keeps runs reproducible; this is a benchmark, not a vault.
        "keyed" => FondDb::open_keyed(path, &DbKey::from_bytes([0x42; 32])).expect("open keyed"),
        "plain" => FondDb::open(path).expect("open plain"),
        other => panic!("unknown backend {other}"),
    }
}

fn write(path: &Path, backend: &str, size: usize, count: usize) -> String {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
    let db = open(path, backend);
    db.conn()
        .execute_batch("CREATE TABLE photo(id INTEGER PRIMARY KEY, bytes BLOB NOT NULL);")
        .unwrap();

    let mut payload = vec![0u8; size];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut commits = Vec::with_capacity(count);
    for _ in 0..count {
        fill(&mut payload, &mut seed);
        let t = Instant::now();
        db.conn()
            .execute("INSERT INTO photo(bytes) VALUES (?1)", params![payload])
            .unwrap();
        commits.push(ms(t));
    }
    let t = Instant::now();
    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    let checkpoint = ms(t);
    drop(db);

    let file = std::fs::metadata(path).unwrap().len() as f64;
    let overhead = file / (size * count) as f64;
    format!(
        "\"count\":{count},\"commit_p50_ms\":{:.2},\"commit_p95_ms\":{:.2},\"checkpoint_ms\":{checkpoint:.1},\"file_over_payload\":{overhead:.4}",
        pct(&commits, 50),
        pct(&commits, 95)
    )
}

fn baseline(path: &Path, backend: &str) -> String {
    let db = open(path, backend);
    let n: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM photo", [], |r| r.get(0))
        .unwrap();
    format!("\"count\":{n}")
}

fn read(path: &Path, backend: &str, stream: bool) -> String {
    let db = open(path, backend);
    let ids: Vec<i64> = {
        let mut stmt = db
            .conn()
            .prepare("SELECT id FROM photo ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };

    let mut buf = vec![0u8; CHUNK];
    let mut sink = 0u64;
    let mut read_one = |id: i64| -> f64 {
        let t = Instant::now();
        if stream {
            let blob = db
                .conn()
                .blob_open(MAIN_DB, "photo", "bytes", id, true)
                .unwrap();
            let mut offset = 0usize;
            loop {
                let n = blob.read_at(&mut buf, offset).unwrap();
                if n == 0 {
                    break;
                }
                sink = sink.wrapping_add(u64::from(buf[n - 1]));
                offset += n;
            }
        } else {
            let bytes: Vec<u8> = db
                .conn()
                .query_row("SELECT bytes FROM photo WHERE id = ?1", [id], |r| r.get(0))
                .unwrap();
            sink = sink.wrapping_add(u64::from(*bytes.last().unwrap()));
        }
        ms(t)
    };

    let first: Vec<f64> = ids.iter().map(|&id| read_one(id)).collect();
    let mut warm = Vec::with_capacity(ids.len() * WARM_PASSES);
    for _ in 0..WARM_PASSES {
        warm.extend(ids.iter().map(|&id| read_one(id)));
    }
    std::hint::black_box(sink);
    format!(
        "\"count\":{},\"first_p50_ms\":{:.2},\"first_p95_ms\":{:.2},\"warm_p50_ms\":{:.2},\"warm_p95_ms\":{:.2}",
        ids.len(),
        pct(&first, 50),
        pct(&first, 95),
        pct(&warm, 50),
        pct(&warm, 95)
    )
}

/// Incompressible bytes (xorshift64*), like a JPEG or HEIC payload.
fn fill(buf: &mut [u8], seed: &mut u64) {
    for chunk in buf.chunks_mut(8) {
        *seed ^= *seed >> 12;
        *seed ^= *seed << 25;
        *seed ^= *seed >> 27;
        let v = seed.wrapping_mul(0x2545_f491_4f6c_dd1d).to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn pct(samples: &[f64], p: usize) -> f64 {
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    let idx = ((s.len() - 1) * p).div_ceil(100);
    s[idx]
}

fn peak_rss_mib() -> f64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the struct it is given; RUSAGE_SELF is valid.
    let usage = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init()
    };
    // ru_maxrss is bytes on Apple platforms and KiB on Linux.
    let bytes = if cfg!(target_vendor = "apple") {
        usage.ru_maxrss as f64
    } else {
        usage.ru_maxrss as f64 * 1024.0
    };
    bytes / (1024.0 * 1024.0)
}
