//! CPU and memory for the status bar's resources cluster.
//!
//! This is a status bar, not a profiler. Everything here is shaped by that:
//! one long-lived `System` refreshed in place rather than a fresh scan per
//! call, only the pids FlagForge AI itself spawned, and no disk, network or
//! sensor probing at all.
//!
//! ## Why the whole tree, not just the pid
//!
//! A pane's pid is a shell; the agent is its child, and on some runtimes a
//! grandchild. Sampling only the pid we spawned reported ~0% for a session
//! pinning a core, which is precisely the case the cluster exists to show. So
//! each session's figures are the sum over its process subtree, walked from the
//! process table we already have in hand.
//!
//! ## Why CPU is divided by core count
//!
//! `sysinfo` reports per-process CPU the way `top` does: 100% means one core
//! saturated, so a healthy agent on a 10-core machine reads as 800% and looks
//! like a runaway. The cluster reports share-of-machine instead, which is what
//! "is this thing eating my laptop" actually means, and it is the same
//! denominator Activity Monitor's own overall figure uses.
//!
//! The divisor deliberately does not come from `System::cpus()`. That list is
//! empty until a *CPU* refresh fills it, and `refresh_processes_specifics` is
//! not one, so reading it here yielded a divisor of one and the normalisation
//! above quietly never happened: a session holding a quarter of one core was
//! published as a quarter of the machine.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// One session's slice of the machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionResourceSample {
    pub session_id: String,
    /// Share of the whole machine, 0–100, already normalised by core count.
    pub cpu_percent: f32,
    /// Resident set size in bytes, summed over the process subtree.
    pub memory_bytes: u64,
}

/// What the status bar renders in one poll.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ResourceReport {
    pub sessions: Vec<SessionResourceSample>,
    /// Share of the whole machine across every sampled session.
    pub total_cpu_percent: f32,
    pub total_memory_bytes: u64,
}

/// The process table, kept between polls.
///
/// CPU usage is a delta between two refreshes: a `System` built fresh on each
/// call has nothing to subtract from and reports 0.0 forever. Holding one
/// instance is what makes the number real, and it is also much the cheaper of
/// the two options.
pub struct ResourceSampler {
    system: Mutex<System>,
    /// Logical cores, resolved once: it cannot change while the app runs.
    cores: f32,
}

/// The denominator that turns `top`-style percentages into a share of the
/// machine. Logical rather than physical, because a `top` percentage is
/// relative to one logical CPU.
fn logical_cores() -> f32 {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get) as f32
}

impl ResourceSampler {
    pub fn new() -> Self {
        Self {
            system: Mutex::new(System::new()),
            cores: logical_cores(),
        }
    }

    /// Samples the given sessions. Unknown or dead pids are simply absent from
    /// the report rather than reported as zero — a pane whose process has gone
    /// has no resources, and saying "0.0 MB" implies we looked and it was idle.
    pub fn sample(&self, sessions: &[(String, u32)]) -> ResourceReport {
        if sessions.is_empty() {
            return ResourceReport::default();
        }

        let Ok(mut system) = self.system.lock() else {
            // A poisoned lock means a previous sample panicked. The status bar
            // is not worth taking the app down for.
            return ResourceReport::default();
        };

        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new().with_cpu().with_memory(),
        );

        // Children indexed by parent, so each session's subtree is a walk
        // rather than a full scan per session.
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, process) in system.processes() {
            if let Some(parent) = process.parent() {
                children.entry(parent).or_default().push(*pid);
            }
        }

        let cores = self.cores;

        let mut samples = Vec::with_capacity(sessions.len());
        for (session_id, pid) in sessions {
            let root = Pid::from_u32(*pid);
            if system.process(root).is_none() {
                continue;
            }

            let mut cpu = 0.0_f32;
            let mut memory = 0_u64;

            // Iterative rather than recursive: a deep or cyclic tree must not
            // be able to blow the stack of a background poll. `seen` guards the
            // cycle case, which pid reuse can genuinely produce.
            let mut stack = vec![root];
            let mut seen = std::collections::HashSet::new();
            while let Some(current) = stack.pop() {
                if !seen.insert(current) {
                    continue;
                }
                if let Some(process) = system.process(current) {
                    cpu += process.cpu_usage();
                    memory += process.memory();
                }
                if let Some(kids) = children.get(&current) {
                    stack.extend(kids.iter().copied());
                }
            }

            samples.push(SessionResourceSample {
                session_id: session_id.clone(),
                // Share of the machine, capped: a burst sampled across a
                // refresh boundary can momentarily exceed the core count.
                cpu_percent: (cpu / cores).clamp(0.0, 100.0),
                memory_bytes: memory,
            });
        }

        let total_cpu = samples.iter().map(|s| s.cpu_percent).sum::<f32>();
        let total_memory = samples.iter().map(|s| s.memory_bytes).sum::<u64>();

        ResourceReport {
            sessions: samples,
            total_cpu_percent: total_cpu.clamp(0.0, 100.0),
            total_memory_bytes: total_memory,
        }
    }
}

impl Default for ResourceSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sampler_with_no_sessions_reports_nothing_rather_than_failing() {
        let sampler = ResourceSampler::new();
        let report = sampler.sample(&[]);
        assert!(report.sessions.is_empty());
        assert_eq!(report.total_memory_bytes, 0);
        assert_eq!(report.total_cpu_percent, 0.0);
    }

    #[test]
    fn a_pid_that_is_not_running_is_absent_rather_than_zero() {
        let sampler = ResourceSampler::new();
        // Pid 0 is never a process FlagForge AI spawned on any supported
        // platform, so it stands in for "this session's process has gone".
        let report = sampler.sample(&[("sess_gone".to_string(), 0)]);
        assert!(
            report.sessions.is_empty(),
            "a dead pid must not be reported as an idle session"
        );
    }

    #[test]
    fn this_very_process_reports_memory_and_a_share_of_the_machine() {
        let sampler = ResourceSampler::new();
        let me = std::process::id();
        // The first refresh establishes the CPU baseline, so the figure worth
        // asserting on is memory; CPU is only checked for being in range.
        let report = sampler.sample(&[("sess_self".to_string(), me)]);
        assert_eq!(report.sessions.len(), 1, "our own pid is running");
        let sample = &report.sessions[0];
        assert!(
            sample.memory_bytes > 0,
            "a live process occupies some memory"
        );
        assert!(
            (0.0..=100.0).contains(&sample.cpu_percent),
            "CPU is a share of the machine, not a multiple of one core: {}",
            sample.cpu_percent
        );
    }

    #[test]
    fn the_divisor_is_the_real_core_count_and_not_a_silent_one() {
        assert_eq!(
            logical_cores(),
            ResourceSampler::new().cores,
            "the sampler must normalise by the machine's cores"
        );
        assert!(
            logical_cores() >= 1.0,
            "a machine running this test has at least one core"
        );
    }

    /// The regression that sent the cluster wrong: the divisor was read from
    /// `System::cpus()`, which `refresh_processes_specifics` never populates, so
    /// `cores` was 1 and a `top`-style percentage was published unchanged. A
    /// session pinning one core reported ~100% of the machine.
    #[cfg(unix)]
    #[test]
    fn a_session_pinning_one_core_reports_one_core_s_share_of_the_machine() {
        let cores = logical_cores();
        if cores < 2.0 {
            // Nothing to normalise, so nothing this test can distinguish.
            return;
        }

        let mut spinner = std::process::Command::new("sh")
            .arg("-c")
            .arg("while :; do :; done")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("a shell to spin");

        let sampler = ResourceSampler::new();
        let sessions = [("sess_spin".to_string(), spinner.id())];

        // `sysinfo` has nothing to subtract until a process has been through two
        // refreshes, so the first samples of a newly seen pid read 0.0 by
        // construction. Poll until there is a real figure to judge.
        let mut cpu = 0.0;
        for _ in 0..6 {
            std::thread::sleep(std::time::Duration::from_millis(600));
            cpu = sampler
                .sample(&sessions)
                .sessions
                .first()
                .map_or(0.0, |sample| sample.cpu_percent);
            if cpu > 0.0 {
                break;
            }
        }

        // Before the assertions, so a failure does not leak a spinning shell.
        let _ = spinner.kill();
        let _ = spinner.wait();

        let one_core = 100.0 / cores;
        assert!(cpu > 0.0, "a busy loop must not read as idle: {cpu}");
        assert!(
            cpu < one_core * 2.0,
            "one saturated core is about {one_core:.1}% of this {cores}-core \
             machine, so {cpu:.1}% means the core-count normalisation is not \
             happening"
        );
    }
}
