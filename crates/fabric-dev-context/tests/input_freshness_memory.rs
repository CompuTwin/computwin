//! RT-ARCH-149: freshness rechecks stream captured files instead of buffering
//! them, with unchanged change-detection and cancellation semantics.
//!
//! The memory test measures heap growth only on its own thread, through a
//! counting global allocator, so concurrently running tests cannot affect it.

use fabric_dev_context::{
    input::{CaptureLimits, InputCapture, InputErrorKind, InputRole},
    service::Cancellation,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicI64, Ordering},
};

struct Counting;

thread_local! {
    static TRACKED: Cell<bool> = const { Cell::new(false) };
    /// Counts this thread's live bytes in THREAD_LIVE only, leaving the
    /// shared LIVE/PEAK of the peak tests untouched.
    static THREAD_TRACKED: Cell<bool> = const { Cell::new(false) };
    static THREAD_LIVE: Cell<i64> = const { Cell::new(0) };
}
static LIVE: AtomicI64 = AtomicI64::new(0);
static PEAK: AtomicI64 = AtomicI64::new(0);

fn tracked() -> bool {
    TRACKED.try_with(Cell::get).unwrap_or(false)
}

fn count_thread(delta: i64) {
    if THREAD_TRACKED.try_with(Cell::get).unwrap_or(false) {
        let _ = THREAD_LIVE.try_with(|live| live.set(live.get() + delta));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() && tracked() {
            let live =
                LIVE.fetch_add(layout.size() as i64, Ordering::SeqCst) + layout.size() as i64;
            PEAK.fetch_max(live, Ordering::SeqCst);
        }
        if !pointer.is_null() {
            count_thread(layout.size() as i64);
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if tracked() {
            LIVE.fetch_sub(layout.size() as i64, Ordering::SeqCst);
        }
        count_thread(-(layout.size() as i64));
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let grown = unsafe { System.realloc(pointer, layout, new_size) };
        if !grown.is_null() && tracked() {
            let delta = new_size as i64 - layout.size() as i64;
            let live = LIVE.fetch_add(delta, Ordering::SeqCst) + delta;
            PEAK.fetch_max(live, Ordering::SeqCst);
        }
        if !grown.is_null() {
            count_thread(new_size as i64 - layout.size() as i64);
        }
        grown
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Peak heap growth of `work` on this thread, relative to its start.
fn peak_heap_growth<T>(work: impl FnOnce() -> T) -> (T, i64) {
    LIVE.store(0, Ordering::SeqCst);
    PEAK.store(0, Ordering::SeqCst);
    TRACKED.with(|flag| flag.set(true));
    let result = work();
    TRACKED.with(|flag| flag.set(false));
    (result, PEAK.load(Ordering::SeqCst))
}

/// Deterministic, incompressible-looking content of an exact length.
fn content(length: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn limits() -> CaptureLimits {
    CaptureLimits {
        max_bytes: 256 * 1024 * 1024,
        max_records: 16,
    }
}

fn captured(root: &Path, path: &Path) -> InputCapture {
    let mut capture = InputCapture::new(&[root.to_path_buf()], limits()).unwrap();
    capture.read_file(path, InputRole::Entry).unwrap();
    capture.verify_unchanged().unwrap();
    capture
}

fn fixture(length: usize) -> (tempfile::TempDir, PathBuf, PathBuf, Vec<u8>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("model.json");
    let bytes = content(length);
    fs::write(&path, &bytes).unwrap();
    (temp, root, path, bytes)
}

#[test]
fn freshness_recheck_streams_large_files_without_buffering_them() {
    const FILE: usize = 32 * 1024 * 1024;
    const BOUND: i64 = 1024 * 1024;
    let (_temp, root, path, _) = fixture(FILE);
    let capture = captured(&root, &path);
    let (result, peak) = peak_heap_growth(|| capture.verify_unchanged());
    result.unwrap();
    assert!(
        peak < BOUND,
        "verifying an unchanged {FILE}-byte file grew the heap by {peak} bytes; \
         the recheck must stream within {BOUND} bytes"
    );
}

/// Sizes straddle the 64 KiB read chunk: empty, partial, exact and multi-chunk.
const SIZES: [usize; 5] = [0, 17, 64 * 1024, 64 * 1024 + 1, 3 * 64 * 1024 + 17];

#[test]
fn unchanged_files_of_every_chunk_shape_verify_and_report_the_same_digest() {
    for size in SIZES {
        let (_temp, root, path, _) = fixture(size);
        let capture = captured(&root, &path);
        let before = serde_json::to_value(capture.dependencies()).unwrap();
        capture.verify_unchanged().unwrap();
        assert_eq!(
            serde_json::to_value(capture.dependencies()).unwrap(),
            before,
            "size {size}"
        );
        let expected = format!("sha256:{}", sha256_hex(&fs::read(&path).unwrap()));
        assert_eq!(
            before[0]["sha256"], expected,
            "size {size}: captured digest is not the exact file digest"
        );
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

fn assert_changed(capture: &InputCapture, what: &str) {
    assert_eq!(
        capture.verify_unchanged().map_err(|error| error.kind),
        Err(InputErrorKind::InputChanged),
        "{what} was not detected"
    );
}

#[test]
fn edited_truncated_and_grown_files_are_rejected_then_restored_files_verify() {
    for size in SIZES.into_iter().filter(|size| *size > 0) {
        let (_temp, root, path, bytes) = fixture(size);
        let capture = captured(&root, &path);
        // Same length, last byte edited: only a full digest can see it.
        let mut edited = bytes.clone();
        *edited.last_mut().unwrap() ^= 0x01;
        fs::write(&path, &edited).unwrap();
        assert_changed(&capture, &format!("size {size}: edit of the final byte"));
        // Same length, first byte edited.
        let mut edited = bytes.clone();
        edited[0] ^= 0x01;
        fs::write(&path, &edited).unwrap();
        assert_changed(&capture, &format!("size {size}: edit of the first byte"));
        fs::write(&path, &bytes[..size - 1]).unwrap();
        assert_changed(&capture, &format!("size {size}: truncation by one byte"));
        let mut grown = bytes.clone();
        grown.push(0);
        fs::write(&path, &grown).unwrap();
        assert_changed(&capture, &format!("size {size}: growth by one byte"));
        fs::write(&path, &bytes).unwrap();
        capture.verify_unchanged().unwrap();
    }
    // An empty capture rejects any growth.
    let (_temp, root, path, _) = fixture(0);
    let capture = captured(&root, &path);
    fs::write(&path, [0]).unwrap();
    assert_changed(&capture, "growth of an empty file");
}

#[test]
fn cancelled_recheck_reports_cancellation_not_change() {
    let (_temp, root, path, bytes) = fixture(3 * 64 * 1024 + 17);
    let capture = captured(&root, &path);
    let cancel = Cancellation::default();
    cancel.cancel();
    assert_eq!(
        capture
            .verify_unchanged_with_cancellation(cancel.clone())
            .map_err(|error| error.kind),
        Err(InputErrorKind::Cancelled)
    );
    // Cancellation takes precedence over an actual change, too.
    fs::write(&path, &bytes[..10]).unwrap();
    assert_eq!(
        capture
            .verify_unchanged_with_cancellation(cancel)
            .map_err(|error| error.kind),
        Err(InputErrorKind::Cancelled)
    );
    assert_changed(&capture, "truncation after a cancelled recheck");
}

/// RT-ARCH-769: the heap a decoded capture retains is bounded by its
/// structural charge, which exceeds the transfer length for many small files.
#[test]
fn decoded_capture_retained_heap_is_bounded_by_its_charge() {
    use fabric_dev_context::{input::TransferLimits, resource_policy::ResourcePolicy};
    const FILES: usize = 2_000;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let limits = CaptureLimits {
        max_bytes: 64 * 1024 * 1024,
        max_records: 16 * FILES,
    };
    let mut capture = InputCapture::new(&[root.clone()], limits).unwrap();
    for index in 0..FILES {
        let path = root.join(format!(
            "component-with-a-deliberately-long-descriptive-file-name-{index:05}.yaml"
        ));
        fs::write(&path, content(16 + index % 7)).unwrap();
        capture.read_file(&path, InputRole::Entry).unwrap();
    }
    let transfer = capture.encode_transfer(TransferLimits::default()).unwrap();
    drop(capture);
    let roots = [root.clone()];
    let mut live = 0;
    let decoded = {
        THREAD_LIVE.with(|live| live.set(0));
        THREAD_TRACKED.with(|flag| flag.set(true));
        let decoded = InputCapture::decode_transfer_with_resource_policy(
            &transfer,
            &roots,
            limits,
            TransferLimits::default(),
            ResourcePolicy::Enforced,
            Cancellation::default(),
        );
        THREAD_TRACKED.with(|flag| flag.set(false));
        if decoded.is_ok() {
            live = THREAD_LIVE.with(Cell::get);
        }
        decoded.unwrap()
    };
    let charge = decoded.retained_heap_bytes().expect("charge fits");
    assert!(
        live as u64 > transfer.len() as u64,
        "the decoded capture retains {live} bytes, not more than its {}-byte transfer",
        transfer.len()
    );
    assert!(
        live as u64 <= charge,
        "the decoded capture retains {live} heap bytes but is charged {charge}"
    );
}
