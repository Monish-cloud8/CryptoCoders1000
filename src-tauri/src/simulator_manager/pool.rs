//! Warm simulator pool for coding agents.
//!
//! Agents borrow a booted slim simulator and return it when they finish.
//! Display capture is independent: a borrowed simulator stays alive with
//! capture suspended while no human is watching.

use super::allowlist::SlimProfileKind;
use super::simctl::{self, SimulatorDevice};
use super::slim::{self, SlimRequest};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PoolSlot {
    pub udid: String,
    pub name: String,
    pub runtime: String,
    pub profile: String,
    pub agent_id: Option<String>,
    pub watched: bool,
}

#[derive(Debug, Clone)]
struct Slot {
    udid: String,
    name: String,
    runtime: String,
    profile: String,
    agent_id: Option<String>,
    watched: bool,
    last_used: Instant,
}

static POOL: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);

fn pool() -> std::sync::MutexGuard<'static, Option<HashMap<String, Slot>>> {
    POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn remember(slot: Slot) {
    pool()
        .get_or_insert_with(HashMap::new)
        .insert(slot.udid.clone(), slot);
}

pub fn list() -> Vec<PoolSlot> {
    pool()
        .as_ref()
        .map(|map| {
            let mut slots: Vec<PoolSlot> = map
                .values()
                .map(|slot| PoolSlot {
                    udid: slot.udid.clone(),
                    name: slot.name.clone(),
                    runtime: slot.runtime.clone(),
                    profile: slot.profile.clone(),
                    agent_id: slot.agent_id.clone(),
                    watched: slot.watched,
                })
                .collect();
            slots.sort_by(|left, right| left.name.cmp(&right.name));
            slots
        })
        .unwrap_or_default()
}

pub fn acquire(
    agent_id: &str,
    device_name: Option<&str>,
    runtime: Option<&str>,
    profile: &str,
) -> Result<SimulatorDevice, String> {
    if agent_id.trim().is_empty() {
        return Err("An agent id is required to borrow a simulator.".into());
    }
    let _ = SlimProfileKind::parse(profile)?;
    if let Some(existing) = pool().as_ref().and_then(|map| {
        map.values()
            .find(|slot| slot.agent_id.as_deref() == Some(agent_id))
            .map(|slot| slot.udid.clone())
    }) {
        return simctl::boot(&existing);
    }
    let idle = pool().as_ref().and_then(|map| {
        map.values()
            .filter(|slot| slot.agent_id.is_none() && slot.profile == profile)
            .min_by_key(|slot| slot.last_used)
            .map(|slot| slot.udid.clone())
    });
    if let Some(udid) = idle {
        if let Some(slot) = pool().as_mut().and_then(|map| map.get_mut(&udid)) {
            slot.agent_id = Some(agent_id.to_string());
            slot.last_used = Instant::now();
        }
        return simctl::boot(&udid);
    }
    let devices = simctl::list_devices()?;
    let candidate = devices.into_iter().find(|device| {
        device.is_available
            && device_name
                .map(|name| device.name.contains(name))
                .unwrap_or(true)
            && runtime
                .map(|wanted| {
                    wanted == "latest"
                        || device.os_version.starts_with(wanted)
                        || device.runtime_id.contains(wanted)
                })
                .unwrap_or(true)
    });
    let Some(device) = candidate else {
        return Err("No matching iOS simulator is installed.".into());
    };
    let booted = simctl::boot(&device.udid)?;
    let request = SlimRequest {
        udid: booted.udid.clone(),
        profile: profile.to_string(),
        keep_features: Vec::new(),
        except_categories: Vec::new(),
        keep_labels: Vec::new(),
        no_reboot: true,
    };
    let _ = slim::enable(request);
    remember(Slot {
        udid: booted.udid.clone(),
        name: booted.name.clone(),
        runtime: booted.os_version.clone(),
        profile: profile.to_string(),
        agent_id: Some(agent_id.to_string()),
        watched: false,
        last_used: Instant::now(),
    });
    Ok(booted)
}

pub fn release(agent_id: &str) -> Result<(), String> {
    let mut guard = pool();
    let Some(map) = guard.as_mut() else {
        return Ok(());
    };
    for slot in map.values_mut() {
        if slot.agent_id.as_deref() == Some(agent_id) {
            slot.agent_id = None;
            slot.watched = false;
            slot.last_used = Instant::now();
        }
    }
    Ok(())
}

pub fn set_watched(udid: &str, watched: bool) -> Result<(), String> {
    simctl::validate_udid(udid)?;
    if let Some(slot) = pool().as_mut().and_then(|map| map.get_mut(udid)) {
        slot.watched = watched;
        slot.last_used = Instant::now();
    }
    Ok(())
}

pub fn is_watched(udid: &str) -> bool {
    pool()
        .as_ref()
        .and_then(|map| map.get(udid).map(|slot| slot.watched))
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_agent_id_is_rejected() {
        assert!(acquire("  ", None, None, "balanced").is_err());
    }
}
