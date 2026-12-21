use fabric_model::codec::{decode_json, try_decode_json_streaming, DocumentContext};
use serde::Deserialize;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountingAllocator;
thread_local! {
    static TRACK: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}
fn count_allocation() {
    if TRACK.try_with(Cell::get).unwrap_or(false) {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
    }
}
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_allocation();
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count_allocation();
        System.realloc(ptr, layout, size)
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[derive(Debug, Deserialize)]
struct Row {
    a: u64,
    b: u64,
    c: u64,
    d: u64,
}

#[test]
fn plain_keys_do_not_require_individual_allocations() {
    const N: usize = 4096;
    let json = format!("[{}]", vec![r#"{"a":1,"b":2,"c":3,"d":4}"#; N].join(","));
    ALLOCATIONS.with(|n| n.set(0));
    TRACK.with(|on| on.set(true));
    let result = try_decode_json_streaming::<Vec<Row>>(json.as_bytes());
    TRACK.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    let rows = result.unwrap();
    assert_eq!(rows.len(), N);
    assert!(rows.iter().all(|r| (r.a, r.b, r.c, r.d) == (1, 2, 3, 4)));
    // Measure the unchanged typed pass independently: serde_ignored also allocates
    // field paths. The preflight may grow its sets, but should not copy each key.
    ALLOCATIONS.with(|n| n.set(0));
    TRACK.with(|on| on.set(true));
    let mut decoder = serde_json::Deserializer::from_slice(json.as_bytes());
    let typed: Vec<Row> =
        serde_ignored::deserialize(&mut decoder, |_| panic!("unexpected ignored field")).unwrap();
    decoder.end().unwrap();
    TRACK.with(|on| on.set(false));
    let typed_allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(typed.len(), N);
    eprintln!("total allocations={allocations}, typed allocations={typed_allocations}, preflight allocations={}", allocations - typed_allocations);
    assert!(
        allocations <= typed_allocations + 2 * N + 64,
        "{N} four-key objects required {allocations} allocations"
    );
}

#[test]
fn duplicate_keys_are_compared_after_unescaping() {
    for json in [
        r#"{"a":1,"a":2}"#,
        r#"{"a":1,"\u0061":2}"#,
        r#"{"\u0061":1,"a":2}"#,
        r#"{"é":1,"\u00e9":2}"#,
        r#"{"\u00e9":1,"é":2}"#,
        r#"{"😀":1,"\ud83d\ude00":2}"#,
        r#"{"\ud83d\ude00":1,"😀":2}"#,
        r#"{"":1,"":2}"#,
        r#"{"\n":1,"\u000a":2}"#,
        r#"{"\u000a":1,"\n":2}"#,
        r#"[{"x":{"a":1,"\u0061":2}}]"#,
    ] {
        assert!(
            try_decode_json_streaming::<serde_json::Value>(json.as_bytes()).is_none(),
            "accepted {json}"
        );
    }
}

#[test]
fn valid_keys_remain_local_to_each_object() {
    for json in [
        r#"[{"a":1},{"a":2}]"#,
        r#"{"a":{"a":1},"b":{"a":2}}"#,
        r#"{"\u0061":1,"b":2,"é":3,"\ud83d\ude00":4,"":5}"#,
    ] {
        assert_eq!(
            try_decode_json_streaming::<serde_json::Value>(json.as_bytes()),
            Some(serde_json::from_str(json).unwrap())
        );
    }
}

#[test]
fn invalid_or_ignored_input_still_requires_strict_fallback() {
    for json in [
        r#"{"a":1,"b":2,"c":3,"d":4,"extra":5}"#,
        r#"{"a":"bad","b":2,"c":3,"d":4}"#,
        r#"{"a":1,"b":2,"c":3,"d":4} {}"#,
        r#"{"a":1,"b":2,"c":3,"d":4"#,
    ] {
        assert!(
            try_decode_json_streaming::<Row>(json.as_bytes()).is_none(),
            "accepted {json}"
        );
    }
}

#[test]
fn duplicate_preflight_precedes_typed_errors_and_duplicate_values() {
    // An earlier type error must not hide the duplicate; the duplicate key must
    // also win over a malformed value at that key.
    for json in [r#"{"a":"bad","a":2}"#, r#"{"a":"bad","a":!}"#] {
        assert!(try_decode_json_streaming::<Row>(json.as_bytes()).is_none());
        let error =
            decode_json::<Row>(json.as_bytes(), DocumentContext::new("fixture", "1")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "fixture document version 1: duplicate mapping key \"a\" at line 1 column 14"
        );
    }
}
