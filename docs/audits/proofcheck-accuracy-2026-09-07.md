# ProofCheck backend accuracy verification — 2026-09-07

Result: ProofCheck performs real checks, but the current source cannot be signed off as an accurate, complete bug/security checker. Reproductions demonstrate both under-reporting and false confirmation, plus inconsistent scores. This audit covers the current dirty working tree, not the installed/released application.

No production behavior was changed. Existing edits were preserved. The only retained additions are this report and its diagnostic Rust harness.

## Verification performed

- `rtk cargo test --manifest-path src-tauri/Cargo.toml --lib proofcheck -- --test-threads=4`: 175 passed, 1,023 filtered out.
- `rtk proxy node --test src/workspace/proofcheck.test.ts src/workspace/proofcheck2.test.ts`: 30 passed.
- Seven additional diagnostic reproductions compiled against the actual crate: all seven reproduced the documented defects/limits. They assert observed behavior, not correct acceptance behavior; passing them does not mean these defects are fixed.
- Inspected the live Tauri host, scan planning/orchestration, source detectors, scanner adapters, investigation/verification, scoring, deduplication, and triage re-scoring.
- Neither `osv-scanner` nor `trivy` was found on the current shell PATH. Scanner parsing was verified with synthetic reports; no actual external scanner/database run or provider-backed end-to-end app scan was performed.
- Checked OSV handling against the primary [OSV schema](https://ossf.github.io/osv-schema/#severity-field), including per-package affected ranges. Fixture CVE identifiers are synthetic.

## Findings

### 1. High: merging can fabricate a confirmed critical finding

Locations: `src-tauri/src/proofcheck/scan.rs:607`, `:614`, `:655`.

Identity matching accepts the same file and CWE even when codes, titles, and line locations differ. Merging then independently takes the stronger severity and a confirmed status. A confirmed medium issue and an unrelated likely critical issue in the same file with the same CWE become one **confirmed critical** issue. The reproduced verdict is `BlockedByCritical`.

This bypasses the intended protection that unconfirmed claims cannot affect scores. Severity and confirmation must remain tied to the same evidence, and CWE alone cannot identify a defect.

### 2. High: distinct vulnerabilities are merged and undercounted

Location: `src-tauri/src/proofcheck/scan.rs:655`.

Two distinct CVE records with different titles but the same CWE in `package-lock.json` parse as two findings and finalize as one. The same rule can collapse independent code defects at separate lines. Package/version, advisory identity/aliases, and source location must participate in identity matching. A shared weakness class is insufficient.

### 3. High: OSV severity and remediation can be wrong

Locations: `src-tauri/src/proofcheck/scanners.rs:241`, `:281`.

When no explicit database severity label exists, `osv_severity` tries parsing the first slash-separated token as a number. OSV CVSS scores are vector strings. The fixture `CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H` is classified as `Medium`, silently losing its critical severity. The parser also does not use package-specific severity entries.

`osv_fixed_version` takes the first fixed event anywhere in the advisory without matching the affected package or the installed version's range. A report for `actual-package@2.4.0`, correctly fixed at `2.4.1`, recommends upgrading to `1.0.1` from an unrelated affected package. This can direct users to a version that does not resolve their vulnerability. Fixes must be selected from the matching package/ecosystem and applicable affected range; unknown severity must not silently become an authoritative medium rating.

### 4. Medium: failed build/test commands disappear from the initial numeric score

Locations: `src-tauri/src/proofcheck/orchestrator.rs:460`, `:463`, `:219`; `src-tauri/src/lib.rs:16329`.

The build/test category is marked evaluated only on command success. A failing command creates a confirmed finding, but its category is omitted from the weighted score. A fixture in which the inferred build and test both fail receives an initial launch score of **100**. Re-scoring exactly the same record via `evaluated_from_stages` produces **75**.

The initial verdict is still blocked by the confirmed critical build failure, so this is not a reproduced false-ready verdict. It is a misleading numeric score and inconsistent re-scoring. Record whether each command completed independently of whether it passed, and use the same execution facts for initial scoring and triage.

### 5. Medium: security coverage and re-scoring disagree

Locations: `src-tauri/src/proofcheck/orchestrator.rs:304`, `:314`, `:616`, `:219`; `src-tauri/src/proofcheck/adversary.rs:400`.

A successful dependency stage sets `evaluated.security = true`; a subsequent unsuccessful investigation overwrites it with `false`. The fixture's initial security score is unavailable, but re-scoring the unchanged record produces **100** because re-scoring uses dependency OR investigation completion.

The same fixture supplies `{"results":[]}` and nevertheless records every discovered manifest as checked. Coverage is inferred from discovery count instead of scanner-reported input coverage. An empty findings report can be legitimate, but cannot by itself prove each discovered manifest was supported and inspected. Additionally, the investigation stage is displayed as complete even when no investigation succeeded. Preserve partial execution facts and distinguish completion of the loop from successful checks.

### 6. Coverage limit: the live source-scan host does not perform runtime probes

Locations: `src-tauri/src/lib.rs:16043`, `:16060`; `src-tauri/src/proofcheck/orchestrator.rs:326`.

`LiveScanHost::authorized_target()` and `send_authorized_local_request()` always return `None`. No local target is launched by this scan host. Runtime agent output is therefore not equivalent to an executed HTTP reproduction. Runtime scoring remains unevaluated, and the current readiness rules require runtime evaluation, so this pipeline cannot establish a positive launch-readiness verdict through actual runtime checks.

This is an intentional ownership safeguard in the current source. A future implementation needs an owned, authorized test target before enabling probes. This observation concerns the current source/dependency scan pipeline, not the separate legacy browser-testing engine.

### 7. Coverage limit: static checks are line-based patterns, not data-flow analysis

Locations: `src-tauri/src/proofcheck/detectors.rs:474`; `src-tauri/src/proofcheck/orchestrator.rs:514`; `src-tauri/src/proofcheck/adversary.rs:106`.

The static detector finds this single-line SQL injection candidate:

```ts
db.query('SELECT * FROM users WHERE id=' + req.query.id);
```

It reports no findings for the equivalent two-line flow:

```ts
const id = req.query.id;
db.query('SELECT * FROM users WHERE id=' + id);
```

This reproduction establishes a limitation of the deterministic detector, not that an available agent would necessarily miss it. Source detector inventory is capped at 800 files; attack-surface discovery/context uses 400-file inventories. Tests/comments and large files are excluded from these checks. Consequently, a clean static result cannot establish absence of vulnerabilities or comprehensive bug coverage.

## What is working

The existing tests exercise real build/test outcome handling, scoped file access, malformed top-level scanner reports, secret redaction, cancellation/process limits, and score/status presentation. Individual heuristic/agent findings stay unconfirmed or likely and do not score before merging. Missing scanners are surfaced. Incomplete scans cannot establish launch readiness under the current verdict rules. These protections are useful but do not cover the reproductions above.

## Reproduction harness

The adjacent `proofcheck-accuracy-2026-09-07.rs` contains the seven diagnostic tests. It was temporarily included inside `src-tauri/src/proofcheck_regression_tests.rs` as follows, then the inclusion was removed after verification:

```rust
mod accuracy_audit_2026_09_07 {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/audits/proofcheck-accuracy-2026-09-07.rs"));
}
```

Command: `rtk proxy cargo test --manifest-path src-tauri/Cargo.toml --lib accuracy_audit_2026_09_07 -- --nocapture`.

Recorded output: `7 passed; 0 failed; 1198 filtered out`; `Failed command fixture: initial score 100, re-score 75`.

Recommended repair order: finding identity and evidence-bound confirmation; OSV severity/remediation; shared execution/coverage state for scoring; then owned runtime testing and stronger cross-line analysis. Convert the diagnostic assertions into desired-behavior regression tests as each defect is fixed.
