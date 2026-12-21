//! Run a test body in a process of its own and report what it cost.
//!
//! A test binary runs its tests as threads of one process, and `getrusage` reports the high-water
//! mark of the whole process. A test that asserts its own peak memory therefore reads the peak of
//! its heaviest neighbour: the gate on 28de0d0c failed with "peaked at 21386 MiB" for a build that
//! peaks at 394 MiB, because a full-200MW test ran in the same binary. [`run`] starts the test
//! binary again for exactly one test, so the figures belong to that test alone.
//!
//! Every test that asserts a time or memory bound uses it. A wall-time bound must hold on the slower
//! gate node inside a full suite (RT-ARCH-915): the owner's stated envelope where there is one,
//! otherwise at least 4 times the test's seconds in a suite on tinkara and at least 1.6 times its
//! largest seconds in a suite on epyc, rounded up; the comment beside it names the figures, the nodes
//! and the commits. Memory bounds do not depend on contention.
//!
//! ```ignore
//! #[path = "support/isolated.rs"]
//! mod isolated;
//!
//! #[test]
//! fn the_full_design_is_bounded() {
//!     let Some(cost) = isolated::run("the_full_design_is_bounded", || {
//!         // the whole body, with its own assertions
//!     }) else {
//!         return; // this is the child: the body ran
//!     };
//!     // 4 x 62 s (tinkara, in the suite of <sha>) and 1.6 x 150 s (epyc, same suite) = 248 s: 300 s.
//!     assert!(cost.seconds < 300.0, "took {:.1} s", cost.seconds);
//!     assert!(cost.peak_mib < 2048, "peaked at {} MiB", cost.peak_mib);
//! }
//! ```
#![allow(dead_code)]

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Instant;

/// What the body cost in its own process.
#[derive(Debug, Clone, Copy)]
pub struct Cost {
    /// Wall time of the body (process start and the test harness are not counted).
    pub seconds: f64,
    /// Maximum resident set of the child process, in MiB.
    pub peak_mib: u64,
}

const CHILD: &str = "COMPUTWIN_ISOLATED_TEST";
const LINE: &str = "COMPUTWIN-ISOLATED";

/// Call it first in the `#[test]` function whose full libtest name is `test` (`module::function`
/// when the test is inside a module of the test binary).
///
/// In the test process it starts the same binary for that one test and returns the child's cost;
/// a child that fails fails the test, with the child's output. In the child it runs `body`, prints
/// the cost and returns `None`, and the caller returns at once.
pub fn run(test: &str, body: impl FnOnce()) -> Option<Cost> {
    if std::env::var(CHILD).as_deref() == Ok(test) {
        let started = Instant::now();
        body();
        println!(
            "{LINE} test={test} seconds={:.3} peak_mib={}",
            started.elapsed().as_secs_f64(),
            peak_rss_mib()
        );
        return None;
    }
    let exe = std::env::current_exe().expect("the path of the test binary");
    let output = Command::new(&exe)
        .args([
            test,
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, test)
        .output()
        .unwrap_or_else(|e| panic!("start {} for {test}: {e}", exe.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // What the child printed (measurements, stage lines) goes where the parent's output goes.
    print!("{stdout}");
    eprint!("{stderr}");
    // The measured CPU figures of the body go to the test log whether the test passes or not.
    for line in stdout.lines() {
        if let Some(at) = line.find(FIGURE) {
            log_at_exit(&line[at..]);
        }
    }
    assert!(
        output.status.success(),
        "{test} failed in its own process ({}):\n{stdout}\n{stderr}",
        output.status
    );
    // A name that matches no test runs nothing and exits 0: the cost line proves the body ran.
    let wanted = format!("{LINE} test={test} ");
    let line = stdout
        .lines()
        .find_map(|line| line.find(&wanted).map(|at| &line[at + wanted.len()..]))
        .unwrap_or_else(|| {
            panic!("{test} did not run in its own process (is that its full name?):\n{stdout}\n{stderr}")
        });
    let field = |name: &str| -> &str {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(name))
            .unwrap_or_else(|| panic!("no {name} in the cost line of {test}: {line}"))
    };
    Some(Cost {
        seconds: field("seconds=").parse().expect("seconds"),
        peak_mib: field("peak_mib=").parse().expect("peak_mib"),
    })
}

/// The maximum resident set of this process so far, in MiB. Inside [`run`]'s body it is the
/// test's own; anywhere else it is the whole test binary's and must not be asserted.
///
/// On Linux `getrusage(RUSAGE_SELF).ru_maxrss` is not the child's own: `exec` folds the resident
/// high-water mark of the address space it replaces into the process's `ru_maxrss`, and the child
/// started by [`run`] replaces a copy of its parent's address space (fork, or the shared one of
/// vfork). A test that ran beside heavier tests of the same binary was therefore reported at the
/// parent's peak (`hyperscale_200mw_source_terms`: 2,153 to 2,283 MiB for a test of about 800).
/// `VmHWM` in `/proc/self/status` is the high-water mark of the current address space only, which
/// `exec` starts afresh, so that is what is read there. macOS has no such inheritance.
pub fn peak_rss_mib() -> u64 {
    // A peak never falls: `VmHWM` is read from counters the kernel folds in lazily, and two reads
    // under load can differ downwards by a page or two, which broke `peak_rss_mib() - before`.
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = peak_rss_mib_now();
    SEEN.fetch_max(now, std::sync::atomic::Ordering::Relaxed)
        .max(now)
}

fn peak_rss_mib_now() -> u64 {
    if cfg!(target_os = "linux") {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            let kib = status.lines().find_map(|line| {
                line.strip_prefix("VmHWM:")
                    .and_then(|rest| rest.trim().strip_suffix("kB"))
                    .and_then(|n| n.trim().parse::<u64>().ok())
            });
            if let Some(kib) = kib {
                return kib / 1024;
            }
        }
    }
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let unit = if cfg!(target_os = "macos") {
        1024 * 1024
    } else {
        1024
    };
    usage.ru_maxrss as u64 / unit
}

const PART: &str = "COMPUTWIN_ISOLATED_PART";
const PART_DEADLINE: &str = "COMPUTWIN_ISOLATED_PART_DEADLINE_SECONDS";

/// [`run`] for a test with several measured parts, each in a process of its own: a test measures
/// the build, then the reopen of what the build wrote, each against its own bound. The caller
/// loops over its parts, calling `run_part(test, part, env, deadline, body)` for each in turn, and returns
/// at the first `None`:
///
/// * in the test process it starts the test binary for `test` with `COMPUTWIN_ISOLATED_PART=part`
///   the selected part's deadline and `env` beside what [`run`] sets, and returns the child's cost. Each line of the child's
///   stderr that starts with `stage_timing ` is written to the real stderr with `write_all`,
///   prefixed by the test and the part: libtest captures `eprint!` of a passing test and not a
///   direct write, and the stage lines belong in the test log. They are written when the test
///   process exits, not at once: a test that runs alone prints `test NAME ... ` before it starts,
///   and lines written meanwhile would split that line from its `ok`, which the line readers of
///   the test runners (`engine_runner.py`, the gate's `parallel_workspace.py`) need whole;
/// * in the child, at the first `run_part` it reaches, it calls `body` with the name of the part
///   its environment names (not the `part` argument), with `deadline` wall seconds for the body.
///   On success it prints the cost line and returns `None`.
pub fn run_part(
    test: &str,
    part: &str,
    env: &[(&str, &str)],
    deadline: u32,
    body: fn(&str),
) -> Option<Cost> {
    if std::env::var(CHILD).as_deref() == Ok(test) {
        let named = std::env::var(PART).expect("the part this process runs");
        let part_deadline = std::env::var(PART_DEADLINE)
            .expect("the deadline of the part this process runs")
            .parse()
            .expect("the part deadline in seconds");
        // Only this part runs in the child. Keep it in the parent's process
        // group so the gate still accounts for its memory.
        unsafe { libc::alarm(part_deadline) };
        let started = Instant::now();
        body(&named);
        let seconds = started.elapsed().as_secs_f64();
        unsafe { libc::alarm(0) };
        println!(
            "{LINE} test={test} part={named} seconds={seconds:.3} peak_mib={}",
            peak_rss_mib()
        );
        return None;
    }
    let exe = std::env::current_exe().expect("the path of the test binary");
    let mut command = Command::new(&exe);
    command
        .args([
            test,
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, test)
        .env(PART, part);
    for (name, value) in env {
        command.env(name, value);
    }
    command.env(PART_DEADLINE, deadline.to_string());
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("start {} for {test} {part}: {e}", exe.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    print!("{stdout}");
    for line in stderr.lines() {
        if line.starts_with("stage_timing ") {
            stage_lines_at_exit(format!("{test} {part} {line}\n").as_bytes());
        } else {
            eprintln!("{line}");
        }
    }
    assert!(
        output.status.signal() != Some(libc::SIGALRM),
        "{test} part {part} exceeded its {deadline} s wall-time bound"
    );
    assert!(
        output.status.success(),
        "{test} part {part} failed in its own process ({}):\n{stdout}\n{stderr}",
        output.status
    );
    let wanted = format!("{LINE} test={test} part={part} ");
    let line = stdout
        .lines()
        .find_map(|line| line.find(&wanted).map(|at| &line[at + wanted.len()..]))
        .unwrap_or_else(|| {
            panic!("{test} part {part} did not run in its own process:\n{stdout}\n{stderr}")
        });
    let field = |name: &str| -> &str {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(name))
            .unwrap_or_else(|| panic!("no {name} in the cost line of {test} {part}: {line}"))
    };
    let cost = Cost {
        seconds: field("seconds=").parse().expect("seconds"),
        peak_mib: field("peak_mib=").parse().expect("peak_mib"),
    };
    log_at_exit(&format!(
        "isolated {test} {part}: {:.1} s, peak {} MiB",
        cost.seconds, cost.peak_mib
    ));
    Some(cost)
}

/// The stage lines of the parts, kept until the test process exits.
static STAGE_LINES: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

extern "C" fn write_stage_lines() {
    use std::io::Write as _;
    if let Ok(lines) = STAGE_LINES.lock() {
        let _ = std::io::stderr().write_all(&lines);
    }
}

/// Write `line` (with its newline) to the real stderr when the test process exits: a line a test
/// wants in the test log whether it passes or not (its measured cost). See [`run_part`] for why not
/// at once.
pub fn log_at_exit(line: &str) {
    stage_lines_at_exit(format!("{line}\n").as_bytes());
}

fn stage_lines_at_exit(line: &[u8]) {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        // SAFETY: `write_stage_lines` only locks a mutex and writes to stderr.
        unsafe {
            libc::atexit(write_stage_lines);
        }
    });
    STAGE_LINES
        .lock()
        .expect("the stage lines")
        .extend_from_slice(line);
}

const FIGURE: &str = "CPU-FIGURE ";

/// Print a measured CPU figure of a body run by [`run`]: the test process writes the line to its
/// stderr at exit, so the engine suite log holds it for a passing test too (the limits are set
/// from those figures).
pub fn cpu_figure(label: &str, seconds: f64) {
    println!("{FIGURE}{label} {seconds:.3} s");
}

/// Run `work` and return its result with the CPU seconds it used, all of it: the closure runs
/// inside a rayon pool of one thread, and the thread CPU clock is read inside the closure. A
/// parallel call of the global-pool kind (`par_iter`, `rayon::join`, `rayon::scope`) made by
/// `work` runs on that thread and is counted; called from a plain thread it would hand the work to
/// the global pool, block the caller, and leave the caller's own CPU clock counting almost
/// nothing. Unlike wall time the figure does not grow when other processes share the machine.
///
/// `BuildCx::for_each_term` (used by `term_lower`) runs on the ambient pool, so it is counted too;
/// it does not count work in a private pool (`BuildCx::with_threads(n)` with `n` above one) or in
/// threads `work` spawns: such a call needs the process CPU clock.
/// `work` must not call `cpu_seconds_of` again (a nested pool would run its work off the
/// measured thread).
pub fn cpu_seconds_of<R: Send>(work: impl FnOnce() -> R + Send) -> (R, f64) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("a rayon pool of one thread");
    pool.install(|| {
        let started = thread_cpu_seconds();
        let result = work();
        (result, thread_cpu_seconds() - started)
    })
}

/// The CPU time this thread has used so far, in seconds. Unlike wall time it does not grow when
/// other processes share the machine. It counts this thread only: for a region that may call
/// into rayon use [`cpu_seconds_of`].
pub fn thread_cpu_seconds() -> f64 {
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    assert_eq!(rc, 0, "clock_gettime(CLOCK_THREAD_CPUTIME_ID)");
    ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
}
