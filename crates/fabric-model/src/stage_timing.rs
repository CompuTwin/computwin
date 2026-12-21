//! Opt-in build-stage timing for scaling measurements (RT-ARCH-814).
//!
//! Set `COMPUTWIN_STAGE_TIMING=1` and each [`mark`] prints one line to stderr:
//! `stage_timing <name> step_ms=<since previous mark> total_ms=<since first mark> cpu_ms=<process CPU since previous mark> cpu_total_ms=<process CPU since first mark> rss_mb=<now> hwm_mb=<peak>`.
//! Memory comes from `/proc/self/status` and CPU time (user plus system, all threads, a stage whose
//! `cpu_ms` equals its `step_ms` ran on one thread) from `/proc/self/stat` (Linux only; zero elsewhere). Unset, a mark is one
//! cached load. It never changes behaviour.
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Clock {
    first: Instant,
    last: Instant,
    first_cpu: u64,
    last_cpu: u64,
}

/// Whether `COMPUTWIN_STAGE_TIMING` is set.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("COMPUTWIN_STAGE_TIMING").is_some_and(|v| v != "0"))
}

fn status_mb(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix(key)?
                    .trim()
                    .strip_suffix("kB")?
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
        })
        .map_or(0, |kb| kb / 1024)
}

/// The process's CPU time (user plus system, every thread) in milliseconds, from
/// `/proc/self/stat` (fields 14 and 15, in clock ticks of 10 ms); zero where there is none.
fn process_cpu_ms() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/self/stat") else {
        return 0;
    };
    // The command name is parenthesised and may hold spaces: count fields after its last `)`.
    let Some(rest) = text.rsplit_once(')').map(|(_, rest)| rest) else {
        return 0;
    };
    let mut fields = rest.split_whitespace().skip(11);
    let user = fields
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let system = fields
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    (user + system) * 10
}

type Spans = std::collections::BTreeMap<&'static str, (u128, u64)>;

static SPANS: Mutex<Spans> = Mutex::new(Spans::new());

/// The time between [`span`] and the drop of its guard, added to the total of `name` (with a
/// count) and printed by the next [`mark`] as `stage_timing_span <name> ms=<total> n=<count>`:
/// for the loops inside one stage, where a mark per iteration is not possible. Spans that run
/// on several threads add up (CPU-like totals). Unset, a span is one cached load.
pub struct Span {
    started: Option<(&'static str, Instant)>,
}

/// Start a [`Span`] named `name`; the guard records it when dropped.
pub fn span(name: &'static str) -> Span {
    Span {
        started: enabled().then(|| (name, Instant::now())),
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, started)) = self.started.take() {
            let nanos = started.elapsed().as_nanos();
            let mut spans = SPANS.lock().unwrap_or_else(|e| e.into_inner());
            let entry = spans.entry(name).or_default();
            entry.0 += nanos;
            entry.1 += 1;
        }
    }
}

/// Record the end of the stage `name`.
pub fn mark(name: &str) {
    if !enabled() {
        return;
    }
    let spans = std::mem::take(&mut *SPANS.lock().unwrap_or_else(|e| e.into_inner()));
    for (span, (nanos, count)) in spans {
        eprintln!(
            "stage_timing_span {span} ms={} n={count} (before {name})",
            nanos / 1_000_000
        );
    }
    static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
    let now = Instant::now();
    let mut guard = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cpu = process_cpu_ms();
    let clock = guard.get_or_insert(Clock {
        first: now,
        last: now,
        first_cpu: cpu,
        last_cpu: cpu,
    });
    eprintln!(
        "stage_timing {name} step_ms={} total_ms={} cpu_ms={} cpu_total_ms={} rss_mb={} hwm_mb={}",
        now.duration_since(clock.last).as_millis(),
        now.duration_since(clock.first).as_millis(),
        cpu.saturating_sub(clock.last_cpu),
        cpu.saturating_sub(clock.first_cpu),
        status_mb("VmRSS:"),
        status_mb("VmHWM:")
    );
    clock.last = now;
    clock.last_cpu = cpu;
}

/// Wall time of named sub-steps of a check, recorded under a label (a corpus design), for the
/// corpus sweep's report (gate speed). Always on and cheap: one lock per recorded step. It never
/// changes behaviour.
pub mod phases {
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::time::Instant;

    static PHASES: Mutex<Vec<(String, String, f64)>> = Mutex::new(Vec::new());

    thread_local! {
        static CURRENT: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Run `f` with `label` as this thread's current label (what [`phase_here`] records under).
    pub fn with_label<T>(label: &str, f: impl FnOnce() -> T) -> T {
        let before = CURRENT.with(|c| c.replace(Some(label.to_owned())));
        let value = f();
        CURRENT.with(|c| *c.borrow_mut() = before);
        value
    }

    /// Run `f` under `label` when there is one (a worker thread carrying on the label of the
    /// thread that spawned it: see [`current`]).
    pub fn with_label_of<T>(label: Option<&str>, f: impl FnOnce() -> T) -> T {
        match label {
            Some(label) => with_label(label, f),
            None => f(),
        }
    }

    /// This thread's current label, for a worker thread to carry on.
    pub fn current() -> Option<String> {
        CURRENT.with(|c| c.borrow().clone())
    }

    /// Run `f` and record its wall time as `name` under `label`.
    pub fn phase<T>(label: &str, name: &str, f: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let value = f();
        record(label, name, started.elapsed().as_secs_f64());
        value
    }

    /// [`phase`] under the thread's current label; nothing is recorded when it has none.
    pub fn phase_here<T>(name: &str, f: impl FnOnce() -> T) -> T {
        match current() {
            Some(label) => phase(&label, name, f),
            None => f(),
        }
    }

    /// The CPU seconds this process has used (user plus system, all threads), from
    /// `/proc/self/stat` (Linux only; zero elsewhere). Clock ticks are taken as 100 per second.
    pub fn process_cpu_seconds() -> f64 {
        let Ok(text) = std::fs::read_to_string("/proc/self/stat") else {
            return 0.0;
        };
        // The command name may hold spaces: the fields after the closing parenthesis count from 3.
        let Some(rest) = text.rsplit(')').next() else {
            return 0.0;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let ticks = |i: usize| {
            fields
                .get(i)
                .and_then(|f| f.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        // utime and stime are fields 14 and 15: indexes 11 and 12 after the state field (3).
        (ticks(11) + ticks(12)) / 100.0
    }

    /// [`phase_here`] that also records the process's CPU seconds over the step as `<name>.cpu`:
    /// CPU seconds against wall seconds say how many CPUs the step kept busy (the whole process
    /// counts, so a step that runs beside others reads high).
    pub fn phase_here_cpu<T>(name: &str, f: impl FnOnce() -> T) -> T {
        match current() {
            Some(label) => {
                let cpu = process_cpu_seconds();
                if super::enabled() {
                    super::mark(&format!("{label} phase {name} start"));
                }
                let value = phase(&label, name, f);
                if super::enabled() {
                    super::mark(&format!("{label} phase {name} end"));
                }
                record(&label, &format!("{name}.cpu"), process_cpu_seconds() - cpu);
                value
            }
            None => f(),
        }
    }

    pub fn record(label: &str, name: &str, seconds: f64) {
        PHASES.lock().unwrap_or_else(|e| e.into_inner()).push((
            label.to_owned(),
            name.to_owned(),
            seconds,
        ));
    }

    /// The phases recorded under `label` since the last take, in recording order.
    pub fn take(label: &str) -> Vec<(String, f64)> {
        let mut all = PHASES.lock().unwrap_or_else(|e| e.into_inner());
        let mut mine = Vec::new();
        all.retain(|(l, name, seconds)| {
            if l == label {
                mine.push((name.clone(), *seconds));
                false
            } else {
                true
            }
        });
        mine
    }
}
