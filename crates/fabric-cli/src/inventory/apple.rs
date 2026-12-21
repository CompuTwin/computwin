//! Apple silicon. Performance classes and L2 groups are logical groups. macOS
//! does not expose a mapping from these groups to thread IDs or individual dies.
use super::{timestamp, Machine};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::BTreeSet, process::Command};

fn sysctl(key: &str) -> Result<String> {
    let out = Command::new("/usr/sbin/sysctl")
        .args(["-n", key])
        .output()?;
    ensure!(out.status.success(), "macOS did not report {key}");
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn number(key: &str) -> Result<u64> {
    let value = sysctl(key)?
        .parse::<u64>()
        .with_context(|| format!("invalid {key}"))?;
    ensure!(value > 0, "expected a positive {key}");
    Ok(value)
}

// System Information may include unrelated display details. Keep only an
// unambiguous core count for this chip and never save its raw response.
fn gpu_cores(chip: &str) -> Option<u64> {
    let out = Command::new("/usr/sbin/system_profiler")
        .args(["SPDisplaysDataType", "-json"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let display: Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut counts = display["SPDisplaysDataType"]
        .as_array()?
        .iter()
        .filter(|gpu| gpu["sppci_model"] == chip)
        .filter_map(|gpu| {
            let value = &gpu["sppci_cores"];
            value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .filter(|n| *n > 0)
        });
    let first = counts.next()?;
    counts.next().is_none().then_some(first)
}

pub(super) fn capture() -> Result<Machine> {
    ensure!(
        cfg!(target_arch = "aarch64"),
        "run the native Apple silicon CLI to import this Mac"
    );
    let chip = sysctl("machdep.cpu.brand_string")?;
    let slug = chip
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(".")
        .to_ascii_lowercase();
    ensure!(
        slug.starts_with("apple.m"),
        "expected an Apple silicon chip name"
    );
    let os = sysctl("kern.osproductversion")?;
    let build = sysctl("kern.osversion")?;
    let observed = timestamp();
    let physical = number("hw.physicalcpu")?;
    let logical = number("hw.logicalcpu")?;
    let memory = number("hw.memsize")?;
    let line = number("hw.cachelinesize")?;
    ensure!(line.is_power_of_two(), "inconsistent cache line size");
    let gpu = gpu_cores(&chip);
    let part = |name: &str, kind: &str| {
        json!({
            "id":format!("observed.{slug}.{name}"),"revision":"1","kind":kind,
            "source":{"reference":"host.json","revision":observed,
                "title":format!("{chip} · macOS {os} ({build}) · sysctl and System Information")}
        })
    };
    let mut machine = Machine::default();
    let mut labels = BTreeSet::new();
    let mut levels = Vec::new();
    let mut groups = Vec::new();
    let mut cpus = Vec::new();
    let mut caches = Vec::new();
    for i in 0..number("hw.nperflevels")? {
        let prefix = format!("hw.perflevel{i}.");
        let name = sysctl(&format!("{prefix}name"))?;
        let label = name.to_ascii_lowercase();
        ensure!(
            !label.is_empty()
                && label.bytes().all(|b| b.is_ascii_lowercase())
                && labels.insert(label.clone()),
            "expected distinct CPU class names"
        );
        let read = |field: &str| number(&format!("{prefix}{field}"));
        let n = read("physicalcpu")?;
        let threads = read("logicalcpu")?;
        let width = read("cpusperl2")?;
        ensure!(
            n == threads && n % width == 0,
            "incomplete {name} core group"
        );
        let data = read("l1dcachesize")?;
        let instruction = read("l1icachesize")?;
        let l2 = read("l2cachesize")?;
        levels.push(json!({"name":name,"physicalcpu":n,"logicalcpu":threads,
            "l1icachesize":instruction,"l1dcachesize":data,"l2cachesize":l2,"cpusperl2":width}));
        groups.push(format!("{n} {label}"));
        let module = format!("observed_{label}");
        machine.module(&module, part(&label, "core"));
        let slots: Vec<_> = (0..n).map(|k| format!("{label}_{k}")).collect();
        for slot in &slots {
            machine.body.push(format!("{module} {slot}();"));
            cpus.push(json!({"path":[slot]}));
            caches.push(json!({"id":format!("{slot}.l1d"),"level":1,"kind":"data",
                "cpu":[[slot]],"capacity_bytes":data,"line_bytes":line}));
            caches.push(
                json!({"id":format!("{slot}.l1i"),"level":1,"kind":"instruction",
                "cpu":[[slot]],"capacity_bytes":instruction}),
            );
        }
        for (id, group) in slots.chunks(width as usize).enumerate() {
            caches.push(
                json!({"id":format!("{label}.l2.{id}"),"level":2,"kind":"unified",
                "cpu":group.iter().map(|slot|[slot]).collect::<Vec<_>>(),"capacity_bytes":l2}),
            );
        }
    }
    ensure!(
        cpus.len() as u64 == physical && physical == logical,
        "inconsistent CPU observation"
    );
    let mut ram = part("memory", "memory");
    ram["facts"] = json!({"capacity":{"value":{"literal":memory},"unit":"bytes"}});
    machine.module("observed_memory", ram);
    machine
        .body
        .push("observed_memory unified_memory();".into());
    machine.summary = vec![
        chip.clone(),
        format!("{physical} CPU cores ({})", groups.join(", ")),
    ];
    if let Some(count) = gpu {
        let mut graphics = part("gpu", "component");
        graphics["facts"] = json!({"core_count":{"value":{"literal":count},"unit":"count"}});
        machine.module("observed_gpu", graphics);
        machine.body.push("observed_gpu graphics();".into());
        machine.summary.push(format!("{count} GPU cores"));
    }
    let mut host = part("host", "computer");
    host["numa"] = json!({"sockets":[{"id":"soc"}],
        "domains":[{"id":"unified","socket_id":"soc","cpu":cpus,"memory":[{"path":["unified_memory"]}]}],
        "caches":caches});
    machine.host("development_mac", host);
    machine.memory = Some(memory);
    machine.line_sizes.insert(line);
    machine.observation = json!({
        "observed":observed,"os":os,"build":build,"model":sysctl("hw.model")?,
        "chip":chip,"gpu_cores":gpu,"physicalcpu":physical,"logicalcpu":logical,
        "memsize":memory,"pagesize":number("hw.pagesize")?,"cachelinesize":line,"perflevels":levels
    });
    Ok(machine)
}
