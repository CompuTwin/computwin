//! Linux CPU/cache sysfs, NUMA nodes and process allocation. A missing mask
//! never grants placement. Preserve contradictory observations in host.json.
use super::{timestamp, Machine};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

type Ids = BTreeSet<u32>;

fn read(file: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(file).ok().map(|s| s.trim().to_owned())
}

fn numbered(path: &Path, prefix: &str) -> BTreeMap<u32, PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let file = entry.ok()?;
            let n = file
                .file_name()
                .to_str()?
                .strip_prefix(prefix)?
                .parse()
                .ok()?;
            Some((n, file.path()))
        })
        .collect()
}

fn mem_total(path: &Path) -> Option<u64> {
    let file = read(path)?;
    let mut fields = file.split_once("MemTotal:")?.1.split_whitespace();
    let kb = fields.next()?.parse::<u64>().ok()?;
    (fields.next()? == "kB" && kb > 0).then(|| kb.checked_mul(1024))?
}

// Intersect a Linux list with the observed IDs without expanding large ranges.
// Keep completeness separate so an offline CPU cannot shrink a sharing group.
fn mask(raw: Option<&str>, known: &Ids) -> Result<(Ids, bool)> {
    let Some(text) = raw.filter(|s| !s.is_empty()) else {
        return Ok((Ids::new(), false));
    };
    let mut result = Ids::new();
    let mut previous = None;
    let mut total = 0u64;
    for item in text.split(',') {
        let (lo, hi) = item.split_once('-').unwrap_or((item, item));
        let lo = lo.parse::<u32>().context("invalid Linux CPU/node list")?;
        let hi = hi.parse::<u32>().context("invalid Linux CPU/node list")?;
        ensure!(
            lo <= hi && previous.is_none_or(|p| p < lo),
            "invalid Linux CPU/node list {text}"
        );
        result.extend(known.range(lo..=hi).copied());
        previous = Some(hi);
        total += u64::from(hi - lo) + 1;
    }
    let complete = result.len() as u64 == total;
    Ok((result, complete))
}

fn allocation(proc: &Path) -> Value {
    let status = read(proc.join("self/status")).unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let mut result = json!({"cpus_allowed":field("Cpus_allowed_list:"),"mems_allowed":field("Mems_allowed_list:"),"cgroup_v2":{}});
    let groups = read(proc.join("self/cgroup")).unwrap_or_default();
    let Some(group) = groups.lines().find_map(|l| l.strip_prefix("0::")) else {
        return result;
    };
    let mounts = read(proc.join("self/mountinfo")).unwrap_or_default();
    for line in mounts.lines() {
        let Some((head, tail)) = line.split_once(" - ") else {
            continue;
        };
        if !tail.starts_with("cgroup2 ") {
            continue;
        }
        let mut fields = head.split_whitespace().skip(3);
        let (Some(root), Some(dir)) = (fields.next(), fields.next()) else {
            continue;
        };
        let Ok(relative) = Path::new(group).strip_prefix(root) else {
            continue;
        };
        if !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            continue;
        }
        let path = Path::new(dir).join(relative);
        for name in [
            "cpu.max",
            "cpuset.cpus.effective",
            "cpuset.mems.effective",
            "memory.max",
        ] {
            result["cgroup_v2"][name] = json!(read(path.join(name)));
        }
        break;
    }
    result
}

#[derive(Serialize)]
struct Cpu {
    cpu: u32,
    socket: Option<u32>,
    core: Option<u32>,
    siblings: Option<String>,
    caches: Vec<Value>,
}

#[derive(Serialize)]
struct Node {
    id: u32,
    cpus: Option<String>,
    distance: Option<String>,
    memory_bytes: Option<u64>,
}

#[cfg(target_os = "linux")]
pub(super) fn capture() -> Result<Machine> {
    observe(Path::new("/sys/devices/system"), Path::new("/proc"))
}

fn observe(sys: &Path, proc: &Path) -> Result<Machine> {
    let root = sys.join("cpu");
    let all = numbered(&root, "cpu");
    let ids: Ids = all.keys().copied().collect();
    let online = read(root.join("online"));
    let ids = if let Some(raw) = &online {
        mask(Some(raw), &ids)?.0
    } else {
        ids
    };
    ensure!(
        !ids.is_empty(),
        "no online CPUs reported by {}",
        root.display()
    );
    let mut cpus = BTreeMap::new();
    let mut machine = Machine::default();
    for &cpu in &ids {
        let dir = &all[&cpu];
        let topo = dir.join("topology");
        let mut caches = Vec::new();
        for path in numbered(&dir.join("cache"), "index").values() {
            let mut cache = json!({});
            for field in [
                "id",
                "level",
                "type",
                "size",
                "shared_cpu_list",
                "coherency_line_size",
                "number_of_sets",
                "ways_of_associativity",
            ] {
                cache[field] = json!(read(path.join(field)));
            }
            if matches!(cache["type"].as_str(), Some("Data" | "Unified")) {
                if let Some(line) = positive(&cache["coherency_line_size"]) {
                    machine.line_sizes.insert(line);
                }
            }
            caches.push(cache);
        }
        cpus.insert(
            cpu,
            Cpu {
                cpu,
                socket: read(topo.join("physical_package_id")).and_then(|s| s.parse().ok()),
                core: read(topo.join("core_id")).and_then(|s| s.parse().ok()),
                siblings: read(topo.join("thread_siblings_list")),
                caches,
            },
        );
    }
    let nodes: Vec<_> = numbered(&sys.join("node"), "node")
        .into_iter()
        .map(|(id, dir)| Node {
            id,
            cpus: read(dir.join("cpulist")),
            distance: read(dir.join("distance")),
            memory_bytes: mem_total(&dir.join("meminfo")),
        })
        .collect();
    let cpu_models: BTreeSet<_> = read(proc.join("cpuinfo"))
        .unwrap_or_default()
        .lines()
        .filter_map(|s| {
            let (label, model) = s.split_once(':')?;
            matches!(label.trim(), "model name" | "Processor").then(|| model.trim().to_owned())
        })
        .collect();
    let time = timestamp();
    let allowed = allocation(proc);
    let arch = std::env::consts::ARCH;
    machine.memory = mem_total(&proc.join("meminfo"));
    machine.observation = json!({"format":"computwin.linux-host-capture.v1","time":time,
        "architecture":arch,"hostname":read(proc.join("sys/kernel/hostname")),"kernel":read(proc.join("sys/kernel/osrelease")),
        "cpu_models":cpu_models,"online":online,"cpus":cpus.values().collect::<Vec<_>>(),"nodes":nodes,
        "memory_bytes":machine.memory,"allocation":allowed});
    machine.summary = vec![
        arch.to_string(),
        format!("{} online logical CPUs", ids.len()),
        format!("{} reported NUMA nodes", nodes.len()),
    ];
    let part = |name: &str, kind: &str| {
        json!({"id":format!("observed.linux.{name}.v1"),"revision":"1","kind":kind,
        "source":{"title":"Linux CPU, cache, NUMA and memory observation","reference":"host.json","revision":time}})
    };
    machine.module("os_thread", part("thread", "cpu"));

    let mut assignments = BTreeMap::<u32, usize>::new();
    let mut by_node = BTreeMap::new();
    for node in &nodes {
        let (members, complete) = mask(node.cpus.as_deref(), &ids)?;
        for cpu in &members {
            *assignments.entry(*cpu).or_default() += 1;
        }
        by_node.insert(node.id, (members, complete));
    }
    let mut domains = Vec::new();
    let mut active = Ids::new();
    for (&node, (members, complete)) in &by_node {
        let Some(socket) = single_socket(members, &cpus) else {
            continue;
        };
        if !complete || members.iter().any(|id| assignments[id] != 1) {
            continue;
        }
        active.extend(members);
        domains.push((node, socket, members));
    }
    let caches = sharing(&cpus, &ids)?;
    let mut paths: BTreeMap<_, _> = ids.iter().map(|&c| (c, vec![format!("cpu_{c}")])).collect();
    // Only complete, reciprocal L3 reports within one socket and node become
    // hierarchy. A sysfs cache ID can repeat across sockets.
    let l3: Vec<_> = caches
        .iter()
        .filter(|cache| {
            cache.level == 3
                && cache.kind == "unified"
                && single_socket(&cache.members, &cpus).is_some()
                && (by_node.is_empty()
                    || domains
                        .iter()
                        .any(|(_, _, group)| cache.members.is_subset(group)))
        })
        .collect();
    let mut id_count = BTreeMap::new();
    for cache in &l3 {
        *id_count.entry(cache.id).or_insert(0usize) += 1;
    }
    for cache in l3 {
        let name = match cache.id {
            Some(id) if id_count[&Some(id)] == 1 => format!("l3_{id}"),
            _ => format!("l3_cpus_{}", cache.first),
        };
        machine.declarations.push(format!("module group_{name};"));
        for cpu in &cache.members {
            machine
                .declarations
                .push(format!("  os_thread cpu_{cpu}();"));
            paths.get_mut(cpu).unwrap().insert(0, name.clone());
        }
        machine.declarations.push("endmodule".into());
        machine.body.push(format!("group_{name} {name}();"));
    }
    for (cpu, path) in &paths {
        if path.len() == 1 {
            machine.body.push(format!("os_thread cpu_{cpu}();"));
        }
    }
    let mut memory = BTreeMap::new();
    let mut sizes = Vec::new();
    for node in &nodes {
        if let Some(bytes) = node.memory_bytes {
            let name = format!("memory_{}", node.id);
            memory.insert(node.id, name.clone());
            sizes.push((name, json!({"literal":bytes})));
        }
    }
    if sizes.is_empty() {
        sizes.push((
            "memory".to_owned(),
            match machine.memory {
                Some(bytes) => json!({"literal":bytes}),
                None => json!({"unknown":"Linux MemTotal was unavailable"}),
            },
        ));
    }
    for (name, value) in sizes {
        let mut ram = part(&name, "memory");
        ram["facts"] = json!({"capacity":{"value":value,"unit":"bytes"}});
        machine.module(&format!("os_{name}"), ram);
        machine.body.push(format!("os_{name} {name}();"));
    }
    let mut host = part("host", "computer");
    let mut local_memory = BTreeMap::new();
    let mut numa = Vec::new();
    let mut sockets = Ids::new();
    for (node, socket, members) in domains {
        sockets.insert(socket);
        let cpu: Vec<_> = members.iter().map(|id| json!({"path":paths[id]})).collect();
        let mut mem = Vec::new();
        if let Some(name) = memory.get(&node) {
            mem.push(json!({"path":[name]}));
            for c in members {
                local_memory.insert(*c, node);
            }
        }
        numa.push(json!({"id":format!("node_{node}"),"socket_id":format!("package_{socket}"),"cpu":cpu,"memory":mem}));
    }
    if !numa.is_empty() {
        let packages: Vec<_> = sockets
            .iter()
            .map(|s| json!({"id":format!("package_{s}")}))
            .collect();
        host["numa"] = json!({"sockets":packages,"domains":numa});
        let instances: Vec<_> = caches
            .into_iter()
            .filter(|cache| cache.members.is_subset(&active))
            .map(|mut cache| {
                let cpu: Vec<_> = cache.members.iter().map(|c| &paths[c]).collect();
                cache.spec["cpu"] = json!(cpu);
                cache.spec
            })
            .collect();
        if !instances.is_empty() {
            host["numa"]["caches"] = json!(instances);
        }
    }
    machine.host("observed_host", host);
    let allowed_cpus = eligible(&ids, &allowed, "cpus_allowed", "cpuset.cpus.effective")?;
    let allowed_nodes = eligible(
        &by_node.keys().copied().collect(),
        &allowed,
        "mems_allowed",
        "cpuset.mems.effective",
    )?;
    let component =
        |name: &str| json!({"kind":"internal_component","owner_path":"host","component_id":name});
    let profile = |worker: Value, ram: Option<&String>| {
        let mut roles = json!({"worker":worker});
        if let Some(name) = ram {
            roles["memory"] = component(name);
        }
        json!({"machine":"host.graph/model.sqlite","roles":roles})
    };
    let worker = json!({"kind":"device","path":"host"});
    let mut profiles =
        json!({"host":profile(worker.clone(),allowed_nodes.iter().find_map(|n|memory.get(n)))});
    for (node, name) in &memory {
        profiles[format!("node_{node}")] = profile(worker.clone(), Some(name));
    }
    for cpu in allowed_cpus {
        let ram = local_memory
            .get(&cpu)
            .filter(|n| allowed_nodes.contains(n))
            .and_then(|n| memory.get(n));
        profiles[format!("cpu_{cpu}")] = profile(component(&paths[&cpu].join("/")), ram);
    }
    machine.profiles =
        Some(json!({"version":1,"default_profile":"host","profiles":profiles,"bindings":[]}));
    Ok(machine)
}

fn eligible(known: &Ids, allocation: &Value, process: &str, effective: &str) -> Result<Ids> {
    let mut ids = mask(allocation[process].as_str(), known)?.0;
    if let Some(raw) = allocation["cgroup_v2"][effective].as_str() {
        ids = mask(Some(raw), &ids)?.0;
    }
    Ok(ids)
}

fn positive(value: &Value) -> Option<u64> {
    value.as_str()?.parse::<u64>().ok().filter(|v| *v > 0)
}

fn single_socket(group: &Ids, cpus: &BTreeMap<u32, Cpu>) -> Option<u32> {
    let socket = cpus[group.first()?].socket?;
    group
        .iter()
        .all(|id| cpus[id].socket == Some(socket))
        .then_some(socket)
}

struct Cache {
    first: u32,
    members: Ids,
    id: Option<u32>,
    level: u8,
    kind: String,
    spec: Value,
}

struct Report<'a> {
    group: Ids,
    complete: bool,
    id: Option<u32>,
    raw: &'a Value,
}

fn sharing(cpus: &BTreeMap<u32, Cpu>, ids: &Ids) -> Result<Vec<Cache>> {
    let mut reports = BTreeMap::<(u8, String), BTreeMap<u32, Vec<Report>>>::new();
    for (&cpu, record) in cpus {
        for cache in &record.caches {
            let Some(level) = positive(&cache["level"]).and_then(|n| u8::try_from(n).ok()) else {
                continue;
            };
            let Some(kind @ ("Data" | "Instruction" | "Unified")) = cache["type"].as_str() else {
                continue;
            };
            let (group, complete) = mask(cache["shared_cpu_list"].as_str(), ids)?;
            let id = cache["id"].as_str().and_then(|id| id.parse().ok());
            reports
                .entry((level, kind.to_ascii_lowercase()))
                .or_default()
                .entry(cpu)
                .or_default()
                .push(Report {
                    group,
                    complete,
                    id,
                    raw: cache,
                });
        }
    }
    let mut result = Vec::new();
    for ((level, kind), by_cpu) in reports {
        let mut claims = BTreeMap::new();
        for entry in by_cpu.values().flatten() {
            for cpu in &entry.group {
                *claims.entry(*cpu).or_insert(0usize) += 1;
            }
        }
        for (&first, rows) in &by_cpu {
            let [report] = rows.as_slice() else { continue };
            let group = &report.group;
            if !report.complete || group.first() != Some(&first) {
                continue;
            }
            if !group.iter().all(|c| claims[c]==group.len() && matches!(
                by_cpu.get(c).map(Vec::as_slice),Some([other]) if other.complete && other.id==report.id && &other.group==group
            )){ continue }
            let mut spec =
                json!({"id":format!("l{level}_{kind}_cpu_{first}"),"level":level,"kind":kind});
            for (key, column) in [
                ("capacity_bytes", "size"),
                ("line_bytes", "coherency_line_size"),
                ("sets", "number_of_sets"),
                ("ways", "ways_of_associativity"),
            ] {
                let value = &report.raw[column];
                if !group.iter().all(|cpu| &by_cpu[cpu][0].raw[column] == value) {
                    continue;
                }
                let n = if column == "size" {
                    value
                        .as_str()
                        .and_then(|s| s.strip_suffix('K'))
                        .and_then(|n| n.parse::<u64>().ok())
                        .and_then(|n| n.checked_mul(1024))
                        .filter(|n| *n > 0)
                } else {
                    positive(value)
                };
                if let Some(n) = n {
                    spec[key] = json!(n);
                }
            }
            result.push(Cache {
                first,
                members: group.clone(),
                id: report.id,
                level,
                kind: kind.clone(),
                spec,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_capture_preserves_evidence_and_limits_worker_profiles() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let sys = tmp.path().join("sys");
        let proc = tmp.path().join("proc");
        fs::create_dir_all(proc.join("self"))?;
        fs::create_dir_all(sys.join("node/node0"))?;
        fs::write(
            proc.join("self/status"),
            "Cpus_allowed_list:\t1\nMems_allowed_list:\t0\n",
        )?;
        fs::write(proc.join("meminfo"), "MemTotal: 1024 kB\n")?;
        fs::write(sys.join("node/node0/cpulist"), "0-1")?;
        fs::write(sys.join("node/node0/meminfo"), "Node 0 MemTotal: 1024 kB\n")?;
        for cpu in 0..2 {
            let dir = sys.join(format!("cpu/cpu{cpu}"));
            fs::create_dir_all(dir.join("topology"))?;
            fs::write(dir.join("topology/physical_package_id"), "0")?;
            let index = dir.join("cache/index0");
            fs::create_dir_all(&index)?;
            for (name, value) in [
                ("id", "7"),
                ("level", "3"),
                ("type", "Unified"),
                ("size", "8192K"),
                ("shared_cpu_list", "0-1"),
                ("coherency_line_size", "64"),
            ] {
                fs::write(index.join(name), value)?;
            }
        }
        let machine = observe(&sys, &proc)?;
        assert_eq!(machine.memory, Some(1 << 20));
        let host = machine.specs.last().unwrap();
        let cache = &host["numa"]["caches"][0];
        assert_eq!(cache["cpu"], json!([["l3_7", "cpu_0"], ["l3_7", "cpu_1"]]));
        assert_eq!(cache["line_bytes"], 64);
        assert_eq!(cache["capacity_bytes"], 8 << 20);
        let profiles = machine.profiles.unwrap();
        assert!(profiles["profiles"].get("cpu_0").is_none());
        assert_eq!(
            profiles["profiles"]["cpu_1"]["roles"]["memory"]["component_id"],
            "memory_0"
        );
        let second = sys.join("cpu/cpu1/cache/index0");
        fs::write(second.join("coherency_line_size"), "128")?;
        let changed = observe(&sys, &proc)?;
        assert!(changed.specs.last().unwrap()["numa"]["caches"][0]
            .get("line_bytes")
            .is_none());
        fs::write(second.join("shared_cpu_list"), "1")?;
        assert!(observe(&sys, &proc)?.specs.last().unwrap()["numa"]
            .get("caches")
            .is_none());
        fs::write(sys.join("node/node0/cpulist"), "0-2")?;
        assert!(observe(&sys, &proc)?
            .specs
            .last()
            .unwrap()
            .get("numa")
            .is_none());
        Ok(())
    }

    #[test]
    fn process_masks_are_required_and_cgroup_can_only_narrow_them() -> Result<()> {
        let ids = Ids::from([0, 1, 3]);
        assert_eq!(mask(Some("0-3"), &ids)?, (ids.clone(), false));
        assert!(mask(Some("1,1"), &ids).is_err());
        assert!(mask(Some("3-1"), &ids).is_err());
        let mut a = json!({"cgroup_v2":{"cpuset.cpus.effective":"1-3"}});
        assert!(eligible(&ids, &a, "cpus_allowed", "cpuset.cpus.effective")?.is_empty());
        a["cpus_allowed"] = json!("0,1");
        assert_eq!(
            eligible(&ids, &a, "cpus_allowed", "cpuset.cpus.effective")?,
            Ids::from([1])
        );
        Ok(())
    }
}
