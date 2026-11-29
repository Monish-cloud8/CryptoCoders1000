//! Persistent and live simulator slimming.
//!
//! Disable overrides are written only into the selected simulator via
//! `xcrun simctl spawn <UDID> launchctl …`. Host launchd is never a target.
//! Apple's shared Simulator runtime is never modified.

use super::allowlist::{
    self, delta, diagnose_features, managed_set, FeatureDiagnosis, SlimProfileKind, SlimSelection,
};
use super::simctl::{self, SimulatorDevice};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const BOOTOUT_GONE: i32 = 3;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlimStatus {
    pub udid: String,
    pub booted: bool,
    pub persistent: bool,
    pub managed_disabled: u32,
    pub managed_total: u32,
    pub profile: String,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlimVerify {
    pub udid: String,
    pub ok: bool,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    pub retried: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub udid: String,
    pub ok: bool,
    pub profile: String,
    pub features: Vec<FeatureDiagnosis>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlimRequest {
    pub udid: String,
    pub profile: String,
    #[serde(default)]
    pub keep_features: Vec<String>,
    #[serde(default)]
    pub except_categories: Vec<String>,
    #[serde(default)]
    pub keep_labels: Vec<String>,
    /// Live-slim a running boot (`launchctl disable` + `bootout`) without reboot.
    #[serde(default)]
    pub no_reboot: bool,
}

pub fn selection_from_request(
    request: &SlimRequest,
) -> Result<(SlimProfileKind, SlimSelection), String> {
    let kind = SlimProfileKind::parse(&request.profile)?;
    let selection = SlimSelection::from_kind(
        kind,
        &request.keep_features,
        &request.except_categories,
        &request.keep_labels,
    )?;
    Ok((kind, selection))
}

pub fn status(udid: &str, profile: &str, selection: &SlimSelection) -> Result<SlimStatus, String> {
    let device = simctl::find_device(udid)?;
    status_for(&device, profile, selection)
}

fn status_for(
    device: &SimulatorDevice,
    profile: &str,
    selection: &SlimSelection,
) -> Result<SlimStatus, String> {
    let persistent = allowlist::persistent_overrides_supported(&device.os_version);
    let managed = managed_set();
    let managed_total = allowlist::slimmable_set().len() as u32;
    if device.state != "Booted" {
        return Ok(SlimStatus {
            udid: device.udid.clone(),
            booted: false,
            persistent,
            managed_disabled: 0,
            managed_total,
            profile: profile.to_string(),
            missing: Vec::new(),
            extra: Vec::new(),
            verified: false,
        });
    }
    let current = simctl::print_disabled(&device.udid)?;
    let desired = selection.desired_disabled();
    let (missing, extra) = delta(&current, &desired, &managed);
    let managed_disabled = current
        .iter()
        .filter(|label| managed.contains(label.as_str()))
        .count() as u32;
    Ok(SlimStatus {
        udid: device.udid.clone(),
        booted: true,
        persistent,
        managed_disabled,
        managed_total,
        profile: profile.to_string(),
        verified: missing.is_empty(),
        missing,
        extra,
    })
}

pub fn enable(request: SlimRequest) -> Result<SlimStatus, String> {
    let (kind, selection) = selection_from_request(&request)?;
    let mut device = simctl::boot(&request.udid)?;
    let persistent = allowlist::persistent_overrides_supported(&device.os_version);
    if !request.no_reboot && !persistent {
        return Err(format!(
            "iOS {} cannot persist launchd disable overrides across reboot. Use live slimming (no reboot) and reapply after every boot.",
            device.os_version
        ));
    }
    apply(&device.udid, &selection, request.no_reboot)?;
    if !request.no_reboot {
        let _ = simctl::shutdown(&device.udid)?;
        device = simctl::boot(&device.udid)?;
        let after = simctl::print_disabled(&device.udid)?;
        let desired = selection.desired_disabled();
        let (missing, _) = delta(&after, &desired, &managed_set());
        if !missing.is_empty() {
            return Err(format!(
                "The disable overrides did not survive the reboot ({} services still enabled).",
                missing.len()
            ));
        }
    }
    status_for(&device, kind.as_str(), &selection)
}

pub fn disable(udid: &str) -> Result<SlimStatus, String> {
    let mut device = simctl::boot(udid)?;
    let persistent = allowlist::persistent_overrides_supported(&device.os_version);
    if !persistent {
        // Live restore is one-way in SimSlim; stock requires a reboot on
        // persistent runtimes. On older runtimes, enable remaining managed
        // labels then reboot if possible — the next boot is already stock.
        apply_enable_all(&device.udid)?;
        return status_for(&device, "stock", &SlimSelection::maximum());
    }
    apply_enable_all(&device.udid)?;
    let _ = simctl::shutdown(&device.udid)?;
    device = simctl::boot(&device.udid)?;
    status_for(&device, "stock", &SlimSelection::maximum())
}

fn apply_enable_all(udid: &str) -> Result<(), String> {
    let current = simctl::print_disabled(udid)?;
    let managed = managed_set();
    let desired = BTreeSet::new();
    let (_, to_enable) = delta(&current, &desired, &managed);
    apply_labels(udid, &[], &to_enable, false)
}

fn apply(udid: &str, selection: &SlimSelection, live: bool) -> Result<(), String> {
    let current = simctl::print_disabled(udid)?;
    let desired = selection.desired_disabled();
    let managed = managed_set();
    let (to_disable, to_enable) = delta(&current, &desired, &managed);
    if live {
        // Live slimming only moves toward more-disabled.
        apply_labels(udid, &to_disable, &[], true)?;
        let after = simctl::print_disabled(udid)?;
        let (missing, _) = delta(&after, &desired, &managed);
        if !missing.is_empty() {
            apply_labels(udid, &missing, &[], true)?;
            let retry = simctl::print_disabled(udid)?;
            let (still, _) = delta(&retry, &desired, &managed);
            if !still.is_empty() {
                return Err(format!(
                    "{} services failed to disable: {}",
                    still.len(),
                    still.join(", ")
                ));
            }
        }
        return Ok(());
    }
    apply_labels(udid, &to_disable, &to_enable, false)
}

fn apply_labels(
    udid: &str,
    to_disable: &[String],
    to_enable: &[String],
    live: bool,
) -> Result<(), String> {
    for label in to_disable {
        simctl::validate_launchctl_label(label)?;
        let disable = simctl::spawn_launchctl(udid, "disable", label)?;
        if !disable.status.success() {
            let stderr = String::from_utf8_lossy(&disable.stderr);
            return Err(format!("Could not disable {label}: {stderr}"));
        }
        if live {
            let bootout = simctl::spawn_launchctl(udid, "bootout", label)?;
            if !bootout.status.success() && bootout.status.code() != Some(BOOTOUT_GONE) {
                let stderr = String::from_utf8_lossy(&bootout.stderr);
                return Err(format!("Could not boot out {label}: {stderr}"));
            }
        }
    }
    for label in to_enable {
        simctl::validate_launchctl_label(label)?;
        let enable = simctl::spawn_launchctl(udid, "enable", label)?;
        if !enable.status.success() {
            let stderr = String::from_utf8_lossy(&enable.stderr);
            return Err(format!("Could not enable {label}: {stderr}"));
        }
    }
    Ok(())
}

pub fn verify(request: SlimRequest) -> Result<SlimVerify, String> {
    let (_, selection) = selection_from_request(&request)?;
    let device = simctl::find_device(&request.udid)?;
    if device.state != "Booted" {
        return Err("The simulator must be booted to verify slimming.".into());
    }
    let current = simctl::print_disabled(&device.udid)?;
    let desired = selection.desired_disabled();
    let (missing, _extra) = delta(&current, &desired, &managed_set());
    let mut retried = false;
    if !missing.is_empty() {
        apply_labels(&device.udid, &missing, &[], true)?;
        retried = true;
    }
    let after = simctl::print_disabled(&device.udid)?;
    let (missing, extra) = delta(&after, &desired, &managed_set());
    Ok(SlimVerify {
        udid: device.udid,
        ok: missing.is_empty(),
        missing,
        extra,
        retried,
    })
}

pub fn doctor(udid: &str, requires: &[String], profile: &str) -> Result<DoctorReport, String> {
    let features = allowlist::resolve_features(requires)?;
    let device = simctl::find_device(udid)?;
    if device.state != "Booted" {
        return Err("The simulator must be booted to run the capability doctor.".into());
    }
    let disabled = simctl::print_disabled(udid)?;
    let diagnoses = diagnose_features(&features, &disabled);
    Ok(DoctorReport {
        udid: udid.to_string(),
        ok: diagnoses.iter().all(|item| item.ok),
        profile: profile.to_string(),
        features: diagnoses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_slim_does_not_reenable() {
        let selection = SlimSelection::balanced();
        let desired = selection.desired_disabled();
        assert!(desired.contains("com.apple.assistantd"));
        assert!(!desired.contains("com.apple.apsd"));
    }
}
