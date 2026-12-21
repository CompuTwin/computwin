//! Embedded static Tcl 9.0.4 interpreter for in-process constraint evaluation.
use libc::{c_char, c_int, c_void, size_t};
use std::{
    collections::VecDeque,
    ffi::CStr,
    slice,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, Once,
    },
    time::Duration,
};

pub const EMBEDDED_TCL_VERSION: &str = "9.0.4";

/// Sources and build inputs that identify the embedded constraint evaluator.
pub fn evaluator_source_bytes() -> [&'static [u8]; 4] {
    [
        include_bytes!("lib.rs"),
        include_bytes!("shim.c"),
        include_bytes!("../build.rs"),
        include_bytes!("../../../tools/verilog/tcl-source.json"),
    ]
}

type InterpCb = extern "C" fn(ctx: *mut c_void, interp_ptr: *mut c_void);

type PutsCb = extern "C" fn(
    ctx: *mut c_void,
    is_stderr: c_int,
    data: *const c_char,
    len: size_t,
    newline: c_int,
    err_out: *mut *mut c_char,
    err_len_out: *mut size_t,
) -> c_int;

type GetsCb =
    extern "C" fn(ctx: *mut c_void, out_data: *mut *mut c_char, out_len: *mut size_t) -> c_int;

extern "C" {
    fn computwin_tcl_init_once();
    fn computwin_tcl_cancel(interp_ptr: *mut c_void);
    fn computwin_tcl_eval(
        script: *const c_char,
        script_len: size_t,
        wall_time_ms: u64,
        max_memory_bytes: size_t,
        ctx: *mut c_void,
        on_interp: InterpCb,
        on_puts: PutsCb,
        on_gets: GetsCb,
        error_info_out: *mut *mut c_char,
        error_info_len_out: *mut size_t,
        timed_out_out: *mut c_int,
        mem_exceeded_out: *mut c_int,
        mem_peak_out: *mut size_t,
    ) -> c_int;
    fn computwin_tcl_free(ptr: *mut c_char);
}

static INIT: Once = Once::new();

pub struct EvalOutput {
    pub stdout: String,
    pub stderr: String,
    pub stdout_bytes: u64,
    pub exit_code: i32,
    pub timed_out: bool,
    pub output_limit_exceeded: bool,
    pub memory_limit_exceeded: bool,
    pub peak_memory_delta: u64,
    pub request_count: u64,
}

struct EvalContext<'a> {
    stdout: String,
    stderr: String,
    stdout_bytes: u64,
    max_output_bytes: u64,
    output_limit_exceeded: bool,
    request_count: u64,
    pending_stdin: VecDeque<String>,
    on_query: &'a mut dyn FnMut(&str) -> Option<String>,
    interp_slot: Arc<(Mutex<usize>, Condvar, AtomicBool)>,
    deadline: Option<std::time::Instant>,
    timed_out_in_gets: bool,
    peak_memory_delta: u64,
}

extern "C" fn rust_on_interp(ctx: *mut c_void, interp_ptr: *mut c_void) {
    let state = unsafe { &mut *(ctx as *mut EvalContext<'_>) };
    let (lock, cvar, _) = &*state.interp_slot;
    let mut guard = lock.lock().unwrap();
    *guard = interp_ptr as usize;
    cvar.notify_all();
}

fn alloc_c_bytes(s: &str) -> (*mut c_char, size_t) {
    unsafe {
        let len = s.len();
        let ptr = libc::malloc(len + 1) as *mut u8;
        if ptr.is_null() {
            return (std::ptr::null_mut(), 0);
        }
        std::ptr::copy_nonoverlapping(s.as_ptr(), ptr, len);
        *ptr.add(len) = 0;
        (ptr as *mut c_char, len)
    }
}

extern "C" fn rust_on_puts(
    ctx: *mut c_void,
    is_stderr: c_int,
    data: *const c_char,
    len: size_t,
    newline: c_int,
    err_out: *mut *mut c_char,
    err_len_out: *mut size_t,
) -> c_int {
    let state = unsafe { &mut *(ctx as *mut EvalContext<'_>) };
    let bytes = unsafe { slice::from_raw_parts(data as *const u8, len) };
    let text = String::from_utf8_lossy(bytes);

    if is_stderr != 0 {
        state.stderr.push_str(&text);
        if newline != 0 {
            state.stderr.push('\n');
        }
        return 0;
    }

    let line_bytes = len as u64 + if newline != 0 { 1 } else { 0 };
    state.stdout_bytes = state.stdout_bytes.saturating_add(line_bytes);
    if state.stdout_bytes > state.max_output_bytes {
        state.output_limit_exceeded = true;
        let msg = format!(
            "constraint evaluator output exceeded limit of {} bytes",
            state.max_output_bytes
        );
        let (p, l) = alloc_c_bytes(&msg);
        unsafe {
            *err_out = p;
            *err_len_out = l;
        }
        return 2;
    }

    if newline != 0 && matches!(text.split('\t').next(), Some("Q" | "E" | "D")) {
        state.request_count += 1;
        if let Some(reply) = (state.on_query)(&text) {
            state.pending_stdin.push_back(reply);
            return 0;
        }
    }

    state.stdout.push_str(&text);
    if newline != 0 {
        state.stdout.push('\n');
    }
    0
}

extern "C" fn rust_on_gets(
    ctx: *mut c_void,
    out_data: *mut *mut c_char,
    out_len: *mut size_t,
) -> c_int {
    let state = unsafe { &mut *(ctx as *mut EvalContext<'_>) };
    if let Some(line) = state.pending_stdin.pop_front() {
        let trimmed = line.trim_end_matches('\n');
        let (p, l) = alloc_c_bytes(trimmed);
        unsafe {
            *out_data = p;
            *out_len = l;
        }
        return 1;
    }
    if let Some(deadline) = state.deadline {
        let now = std::time::Instant::now();
        if deadline > now {
            std::thread::sleep(deadline - now);
        }
        state.timed_out_in_gets = true;
    }
    0
}

/// Evaluate a Tcl script in a fresh, thread-local Tcl 9.0.4 interpreter.
pub fn eval_script<F>(
    script: &str,
    wall_time: Duration,
    max_output_bytes: usize,
    max_memory_bytes: usize,
    mut on_query: F,
) -> EvalOutput
where
    F: FnMut(&str) -> Option<String>,
{
    INIT.call_once(|| unsafe {
        computwin_tcl_init_once();
    });

    let interp_slot = Arc::new((Mutex::new(0usize), Condvar::new(), AtomicBool::new(false)));
    let watcher_done = Arc::new(AtomicBool::new(false));
    let cancelled_by_watcher = Arc::new(AtomicBool::new(false));
    let _unused = AtomicUsize::new(0);

    let watcher = if !wall_time.is_zero() {
        let slot = Arc::clone(&interp_slot);
        let done = Arc::clone(&watcher_done);
        let cancelled = Arc::clone(&cancelled_by_watcher);
        Some(std::thread::spawn(move || {
            let (lock, cvar, _) = &*slot;
            let mut guard = lock.lock().unwrap();
            let deadline = std::time::Instant::now() + wall_time;
            loop {
                if done.load(Ordering::Acquire) {
                    return;
                }
                let now = std::time::Instant::now();
                if now >= deadline {
                    if *guard != 0 {
                        cancelled.store(true, Ordering::Release);
                        unsafe {
                            computwin_tcl_cancel(*guard as *mut c_void);
                        }
                    }
                    return;
                }
                let rem = deadline.saturating_duration_since(now);
                let (g, _) = cvar.wait_timeout(guard, rem).unwrap();
                guard = g;
            }
        }))
    } else {
        None
    };

    let mut ctx = EvalContext {
        stdout: String::new(),
        stderr: String::new(),
        stdout_bytes: 0,
        max_output_bytes: max_output_bytes as u64,
        output_limit_exceeded: false,
        request_count: 0,
        pending_stdin: VecDeque::new(),
        on_query: &mut on_query,
        interp_slot: Arc::clone(&interp_slot),
        deadline: (!wall_time.is_zero()).then(|| std::time::Instant::now() + wall_time),
        timed_out_in_gets: false,
        peak_memory_delta: 0,
    };

    let wall_ms = u64::try_from(wall_time.as_millis()).unwrap_or(u64::MAX);
    let mut err_ptr: *mut c_char = std::ptr::null_mut();
    let mut err_len: size_t = 0;
    let mut timed_out: c_int = 0;
    let mut mem_exceeded: c_int = 0;
    let mut mem_peak: size_t = 0;

    let exit_code = unsafe {
        computwin_tcl_eval(
            script.as_ptr() as *const c_char,
            script.len(),
            wall_ms,
            max_memory_bytes,
            (&mut ctx as *mut EvalContext<'_>) as *mut c_void,
            rust_on_interp,
            rust_on_puts,
            rust_on_gets,
            &mut err_ptr,
            &mut err_len,
            &mut timed_out,
            &mut mem_exceeded,
            &mut mem_peak,
        )
    };

    watcher_done.store(true, Ordering::Release);
    {
        let (lock, cvar, _) = &*interp_slot;
        let _guard = lock.lock().unwrap();
        cvar.notify_all();
    }
    if let Some(handle) = watcher {
        let _ = handle.join();
    }
    let memory_limit_exceeded = mem_exceeded != 0;
    ctx.peak_memory_delta = mem_peak as u64;
    if cancelled_by_watcher.load(Ordering::Acquire) || ctx.timed_out_in_gets {
        timed_out = 1;
    }

    if !err_ptr.is_null() {
        let err_str = unsafe {
            let bytes = slice::from_raw_parts(err_ptr as *const u8, err_len);
            String::from_utf8_lossy(bytes).into_owned()
        };
        unsafe {
            computwin_tcl_free(err_ptr);
        }
        if !ctx.stderr.is_empty() && !ctx.stderr.ends_with('\n') {
            ctx.stderr.push('\n');
        }
        ctx.stderr.push_str(&err_str);
        if !ctx.stderr.ends_with('\n') {
            ctx.stderr.push('\n');
        }
    }

    let _ = CStr::from_bytes_with_nul(b"\0");
    EvalOutput {
        stdout: ctx.stdout,
        stderr: ctx.stderr,
        stdout_bytes: ctx.stdout_bytes,
        exit_code,
        timed_out: timed_out != 0 && !memory_limit_exceeded && !ctx.output_limit_exceeded,
        output_limit_exceeded: ctx.output_limit_exceeded,
        memory_limit_exceeded,
        peak_memory_delta: ctx.peak_memory_delta,
        request_count: ctx.request_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" {
        fn TclpAlloc(size: size_t) -> *mut c_void;
        fn TclpFree(ptr: *mut c_void);
        fn TclpRealloc(ptr: *mut c_void, size: size_t) -> *mut c_void;
        fn computwin_tcl_attempt_realloc_exceeded(ptr: *mut c_void, size: size_t) -> c_int;
    }

    #[test]
    fn embedded_tcl_reports_9_0_4_and_handles_safe_interp_and_queries() {
        let out = eval_script(
            r#"
            puts [info patchlevel]
            puts "Q\thello"
            flush stdout
            gets stdin reply
            puts "got:$reply"
            set s [interp create -safe]
            puts [$s eval {expr {21 * 2}}]
            "#,
            Duration::from_secs(5),
            65536,
            0,
            |q| Some(format!("R\t{}", q.trim_start_matches("Q\t"))),
        );
        assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
        assert!(!out.timed_out);
        assert!(!out.output_limit_exceeded);
        assert_eq!(out.request_count, 1);
        assert_eq!(out.stdout, "9.0.4\ngot:R\thello\n42\n");
    }

    #[test]
    fn embedded_tcl_enforces_wall_time_and_output_limits() {
        let timed = eval_script(
            "while {1} { incr x }",
            Duration::from_millis(50),
            65536,
            0,
            |_| None,
        );
        assert_ne!(timed.exit_code, 0);
        assert!(timed.timed_out);

        let flooded = eval_script(
            "for {set i 0} {$i < 100} {incr i} { puts 0123456789 }",
            Duration::from_secs(5),
            32,
            0,
            |_| None,
        );
        assert_ne!(flooded.exit_code, 0);
        assert!(flooded.output_limit_exceeded);
    }

    #[test]
    fn embedded_tcl_counts_cumulative_live_memory_and_cancels_without_exiting() {
        const GROW: &str =
            "set items {}\nfor {set i 0} {$i < 4000000} {incr i} {lappend items $i}\n";
        let enough = eval_script(
            GROW,
            Duration::from_secs(120),
            1024,
            2 * 1024 * 1024 * 1024usize,
            |_| None,
        );
        assert_eq!(enough.exit_code, 0, "{}", enough.stderr);
        assert!(!enough.memory_limit_exceeded);
        assert!(enough.peak_memory_delta > 64 * 1024 * 1024);
        assert!(enough.peak_memory_delta < 2 * 1024 * 1024 * 1024);

        let tight = eval_script(
            GROW,
            Duration::from_secs(120),
            1024,
            64 * 1024 * 1024,
            |_| None,
        );
        assert_ne!(tight.exit_code, 0);
        assert!(tight.memory_limit_exceeded);
        assert!(tight.peak_memory_delta > 64 * 1024 * 1024);

        let caught_allocation_error = eval_script(
            "catch {string repeat x 1000000000}; puts continued",
            Duration::from_secs(10),
            1024,
            64 * 1024 * 1024,
            |_| None,
        );
        assert_ne!(caught_allocation_error.exit_code, 0);
        assert!(caught_allocation_error.memory_limit_exceeded);
        assert!(!caught_allocation_error.stdout.contains("continued"));

        let small = eval_script(
            "for {set i 0} {$i < 100000} {incr i} {}\n",
            Duration::from_secs(10),
            1024,
            64 * 1024 * 1024,
            |_| None,
        );
        assert_eq!(small.exit_code, 0, "{}", small.stderr);
        assert!(!small.memory_limit_exceeded);

        let ordinary_growth_and_shrink = eval_script(
            "set value {}; for {set i 0} {$i < 200000} {incr i} {append value x}; set value {}; for {set i 0} {$i < 200000} {incr i} {append value y}; string length $value",
            Duration::from_secs(20),
            1024,
            64 * 1024 * 1024,
            |_| None,
        );
        assert_eq!(
            ordinary_growth_and_shrink.exit_code, 0,
            "{}",
            ordinary_growth_and_shrink.stderr
        );
        assert!(!ordinary_growth_and_shrink.memory_limit_exceeded);

        let author_exit = eval_script("exit 7", Duration::from_secs(5), 1024, 0, |_| None);
        assert_eq!(author_exit.exit_code, 7);
        let after_exit = eval_script("puts still-alive", Duration::from_secs(5), 1024, 0, |_| {
            None
        });
        assert_eq!(after_exit.exit_code, 0, "{}", after_exit.stderr);
        assert_eq!(after_exit.stdout, "still-alive\n");
    }

    #[test]
    fn freeing_a_transferred_tcl_block_does_not_exhaust_the_next_budget() {
        INIT.call_once(|| unsafe { computwin_tcl_init_once() });
        // A system-sized block keeps this independent of the small-block caches
        // used to create the interpreter. Hand off exclusive ownership by join.
        let block = std::thread::spawn(|| unsafe { TclpAlloc(64 * 1024) as usize })
            .join()
            .unwrap();
        assert_ne!(block, 0);
        unsafe { TclpFree(block as *mut c_void) };
        let out = eval_script(
            "puts [expr {6 * 7}]",
            Duration::from_secs(5),
            1024,
            16 * 1024 * 1024,
            |_| None,
        );
        assert!(
            !out.memory_limit_exceeded,
            "peak = {}",
            out.peak_memory_delta
        );
        assert_eq!(out.exit_code, 0, "{}", out.stderr);
        assert_eq!(out.stdout, "42\n");
    }

    #[test]
    fn a_remote_free_returns_space_to_the_live_tcl_evaluation() {
        const MIB: usize = 1024 * 1024;
        let out = eval_script(
            "puts \"Q\\trequest\"",
            Duration::from_secs(5),
            1024,
            8 * MIB,
            |_| {
                // Transfer the only pointer, wait for the free, then reuse the
                // budget. Charging both blocks at once would exceed it.
                let block = unsafe { TclpAlloc(5 * MIB) } as usize;
                std::thread::spawn(move || unsafe { TclpFree(block as *mut c_void) })
                    .join()
                    .unwrap();
                unsafe { TclpFree(TclpAlloc(5 * MIB)) };
                Some("R".into())
            },
        );
        assert_eq!(out.exit_code, 0, "{}", out.stderr);
        assert!(!out.memory_limit_exceeded);
        assert!((5 * MIB as u64..8 * MIB as u64).contains(&out.peak_memory_delta));
    }

    #[test]
    fn live_tcl_blocks_belong_to_the_evaluation_that_allocated_them() {
        const MIB: usize = 1024 * 1024;
        let mut retained = std::ptr::null_mut();
        let evaluate = |callback: &mut dyn FnMut()| {
            eval_script(
                "puts \"Q\\trequest\"",
                Duration::from_secs(5),
                1024,
                8 * MIB,
                |_| {
                    callback();
                    Some("R".into())
                },
            )
        };
        let first = evaluate(&mut || unsafe {
            retained = TclpAlloc(5 * MIB);
        });
        assert!(!retained.is_null());
        assert_eq!(first.exit_code, 0, "{}", first.stderr);
        assert!(first.peak_memory_delta >= 5 * MIB as u64);

        // The previous interpreter's live block is neither a charge nor a
        // credit on this one's budget. A successful resize transfers ownership.
        let second = evaluate(&mut || unsafe {
            retained = TclpRealloc(retained, 3 * MIB);
        });
        assert!(!retained.is_null());
        assert_eq!(second.exit_code, 0, "{}", second.stderr);
        assert!(
            (3 * MIB as u64..4 * MIB as u64).contains(&second.peak_memory_delta),
            "peak = {}",
            second.peak_memory_delta
        );

        let mut denied = false;
        let third = evaluate(&mut || unsafe {
            let current = TclpAlloc(4 * MIB);
            denied = computwin_tcl_attempt_realloc_exceeded(retained, 6 * MIB) != 0;
            TclpFree(current);
            TclpFree(retained);
        });
        assert!(denied && third.memory_limit_exceeded);
        assert!(third.peak_memory_delta >= 10 * MIB as u64);
    }

    #[test]
    fn embedded_tcl_memory_accounting_is_isolated_between_threads() {
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        eval_script(
                            "set items {}; for {set i 0} {$i < 100000} {incr i} {lappend items $i}",
                            Duration::from_secs(20),
                            1024,
                            64 * 1024 * 1024,
                            |_| None,
                        )
                    })
                })
                .collect();
            for handle in handles {
                let out = handle.join().expect("Tcl evaluation thread panicked");
                assert_eq!(out.exit_code, 0, "{}", out.stderr);
                assert!(!out.memory_limit_exceeded);
                assert!(out.peak_memory_delta < 64 * 1024 * 1024);
            }
        });
    }
}
