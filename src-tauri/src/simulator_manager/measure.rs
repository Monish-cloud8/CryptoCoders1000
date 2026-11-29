//! Simulator resource measurement.
//!
//! Matches SimSlim: walk the simulator's `launchd_sim` tree and sum
//! `phys_footprint` (Activity Monitor "Memory"), not RSS.

use super::simctl;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub processes: u32,
    pub bytes: u64,
    pub cpu_percent: f64,
    pub disk_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BaselineComparison {
    pub before: Option<Measurement>,
    pub after: Measurement,
    pub saved_bytes: Option<u64>,
    pub cpu_improved: Option<bool>,
}

static BASELINES: Mutex<Option<HashMap<String, Measurement>>> = Mutex::new(None);

fn baselines() -> std::sync::MutexGuard<'static, Option<HashMap<String, Measurement>>> {
    BASELINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn record_baseline(udid: &str, measurement: Measurement) {
    baselines()
        .get_or_insert_with(HashMap::new)
        .insert(udid.to_string(), measurement);
}

pub fn baseline(udid: &str) -> Option<Measurement> {
    baselines().as_ref().and_then(|map| map.get(udid).cloned())
}

pub fn compare(udid: &str, after: Measurement) -> BaselineComparison {
    let before = baseline(udid);
    let saved_bytes = before
        .as_ref()
        .map(|before| before.bytes.saturating_sub(after.bytes));
    let cpu_improved = before
        .as_ref()
        .map(|before| after.cpu_percent <= before.cpu_percent);
    BaselineComparison {
        before,
        after,
        saved_bytes,
        cpu_improved,
    }
}

pub fn measure(udid: &str) -> Result<Measurement, String> {
    simctl::validate_udid(udid)?;
    let root = sim_launchd_pid(udid)?;
    let snap = process_snapshot()?;
    let footprint = footprint_by_pid()?;
    let mut measurement = measure_tree(root, &snap, &footprint);
    if let Ok(device) = simctl::find_device(udid) {
        measurement.disk_bytes = device.data_path.as_deref().and_then(dir_size);
    }
    Ok(measurement)
}

fn sim_launchd_pid(udid: &str) -> Result<i32, String> {
    let output = Command::new("/usr/bin/pgrep")
        .args(["-f", &format!("{udid}/data/var/run/launchd_bootstrap")])
        .output()
        .map_err(|error| format!("Could not locate the simulator process tree: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let pid = text
        .split_whitespace()
        .next()
        .and_then(|token| token.parse().ok())
        .ok_or_else(|| format!("Simulator {udid} does not appear to be booted."))?;
    Ok(pid)
}

struct PsSnapshot {
    children: HashMap<i32, Vec<i32>>,
    cpu: HashMap<i32, f64>,
}

fn process_snapshot() -> Result<PsSnapshot, String> {
    let output = Command::new("/bin/ps")
        .args(["-axo", "pid,ppid,%cpu,comm"])
        .output()
        .map_err(|error| format!("Could not read process list: {error}"))?;
    Ok(parse_ps(&String::from_utf8_lossy(&output.stdout)))
}

pub fn parse_ps(out: &str) -> PsSnapshot {
    let mut snap = PsSnapshot {
        children: HashMap::new(),
        cpu: HashMap::new(),
    };
    for line in out.lines() {
        let mut fields = line.split_whitespace();
        let Some(pid) = fields.next().and_then(|token| token.parse().ok()) else {
            continue;
        };
        let Some(ppid) = fields.next().and_then(|token| token.parse().ok()) else {
            continue;
        };
        let Some(cpu) = fields.next().and_then(|token| token.parse().ok()) else {
            continue;
        };
        snap.children.entry(ppid).or_default().push(pid);
        snap.cpu.insert(pid, cpu);
    }
    snap
}

fn footprint_by_pid() -> Result<HashMap<i32, u64>, String> {
    let output = Command::new("/usr/bin/top")
        .args(["-l", "1", "-stats", "pid,mem"])
        .output()
        .map_err(|error| format!("Could not read process footprints: {error}"))?;
    Ok(parse_top_mem(&String::from_utf8_lossy(&output.stdout)))
}

pub fn parse_top_mem(out: &str) -> HashMap<i32, u64> {
    let mut mem = HashMap::new();
    for line in out.lines() {
        let mut fields = line.split_whitespace();
        let Some(pid) = fields.next().and_then(|token| token.parse::<i32>().ok()) else {
            continue;
        };
        let Some(size) = fields.next() else {
            continue;
        };
        mem.insert(pid, parse_bytes(size));
    }
    mem
}

pub fn parse_bytes(raw: &str) -> u64 {
    let trimmed = raw.trim().trim_end_matches('+');
    if trimmed.is_empty() {
        return 0;
    }
    let (mult, number) = match trimmed.as_bytes().last().copied() {
        Some(b'K') | Some(b'k') => (1u64 << 10, &trimmed[..trimmed.len() - 1]),
        Some(b'M') | Some(b'm') => (1u64 << 20, &trimmed[..trimmed.len() - 1]),
        Some(b'G') | Some(b'g') => (1u64 << 30, &trimmed[..trimmed.len() - 1]),
        Some(b'B') | Some(b'b') => (1, &trimmed[..trimmed.len() - 1]),
        _ => (1, trimmed),
    };
    number
        .parse::<f64>()
        .ok()
        .map(|value| (value * mult as f64) as u64)
        .unwrap_or(0)
}

fn measure_tree(root: i32, snap: &PsSnapshot, footprint: &HashMap<i32, u64>) -> Measurement {
    let mut seen = HashSet::new();
    let mut stack = vec![root];
    let mut processes = 0u32;
    let mut bytes = 0u64;
    let mut cpu = 0.0;
    while let Some(pid) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        processes += 1;
        bytes += footprint.get(&pid).copied().unwrap_or(0);
        cpu += snap.cpu.get(&pid).copied().unwrap_or(0.0);
        if let Some(children) = snap.children.get(&pid) {
            stack.extend(children);
        }
    }
    Measurement {
        processes,
        bytes,
        cpu_percent: cpu,
        disk_bytes: None,
    }
}

fn dir_size(path: &str) -> Option<u64> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.is_file() {
        return Some(metadata.len());
    }
    // Allocated size via `du -sk` is closer to SimSlim's size command and
    // avoids walking millions of files on the UI thread.
    let output = Command::new("/usr/bin/du")
        .args(["-sk", path])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let kib = text.split_whitespace().next()?.parse::<u64>().ok()?;
    Some(kib.saturating_mul(1024))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesView {
    pub measurement: Measurement,
    pub comparison: BaselineComparison,
    pub captured_at_ms: u128,
}

pub fn resources(udid: &str) -> Result<ResourcesView, String> {
    let measurement = measure(udid)?;
    Ok(ResourcesView {
        comparison: compare(udid, measurement.clone()),
        measurement,
        captured_at_ms: Instant::now().elapsed().as_millis().saturating_add(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or(Duration::ZERO)
                .as_millis(),
        ),
    })
}

/// Boot duration from first Booted observation, stored in-process.
static BOOT_MARKS: Mutex<Option<BTreeMap<String, Instant>>> = Mutex::new(None);

pub fn mark_boot(udid: &str) {
    BOOT_MARKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(BTreeMap::new)
        .insert(udid.to_string(), Instant::now());
}

pub fn boot_duration_ms(udid: &str) -> Option<u64> {
    BOOT_MARKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(udid))
        .map(|started| started.elapsed().as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bytes_understands_top_units() {
        assert_eq!(parse_bytes("12M"), 12 << 20);
        assert_eq!(parse_bytes("1.5G"), (1.5f64 * (1u64 << 30) as f64) as u64);
        assert_eq!(parse_bytes("512K+"), 512 << 10);
    }

    #[test]
    fn tree_sum_uses_footprint_not_rss() {
        let snap = parse_ps("1 0 1.0 /sbin/launchd\n10 1 2.0 launchd_sim\n11 10 0.5 apsd\n");
        let mut footprint = HashMap::new();
        footprint.insert(10, 1000);
        footprint.insert(11, 250);
        let measurement = measure_tree(10, &snap, &footprint);
        assert_eq!(measurement.processes, 2);
        assert_eq!(measurement.bytes, 1250);
        assert!((measurement.cpu_percent - 2.5).abs() < f64::EPSILON);
    }

    #[test]
    fn cpu_claim_requires_a_before_sample() {
        let after = Measurement {
            processes: 70,
            bytes: 1_000,
            cpu_percent: 3.0,
            disk_bytes: None,
        };
        let comparison = compare("missing", after);
        assert!(comparison.cpu_improved.is_none());
        assert!(comparison.saved_bytes.is_none());
    }
}
