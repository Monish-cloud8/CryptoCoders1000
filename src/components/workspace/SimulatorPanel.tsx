import { useCallback, useEffect, useRef, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Button } from "../Button";
import { AlertIcon, CheckIcon, RefreshIcon } from "../Icons";
import {
  errorMessage,
  simulatorBoot,
  simulatorEnsureDevice,
  simulatorDisplaySetPolicy,
  simulatorDisplayStart,
  simulatorDisplayStop,
  simulatorInput,
  simulatorLoadConfig,
  simulatorLogs,
  simulatorRecordBaseline,
  simulatorRequestPermissions,
  simulatorResources,
  simulatorSlimDisable,
  simulatorSlimDoctor,
  simulatorSlimEnable,
  simulatorSlimStatus,
  simulatorShutdown,
  simulatorSnapshot,
  simulatorTakeScreenshot,
  simulatorWorkspace,
} from "../../lib/api";
import type {
  SimulatorDevice,
  SimulatorDisplayStatus,
  SimulatorDoctorReport,
  SimulatorPermissionStatus,
  SimulatorProjectConfig,
  SimulatorResources,
  SimulatorSlimStatus,
  SimulatorWorkspace,
} from "../../types";

type SimulatorPanelProps = {
  visible: boolean;
  focused: boolean;
  projectPath: string;
};

type FramePayload = {
  udid: string;
  mimeType: string;
  imageBase64: string;
  width: number;
  height: number;
};

function formatBytes(bytes: number): string {
  if (bytes >= 1 << 30) return `${(bytes / (1 << 30)).toFixed(2)} GB`;
  return `${(bytes / (1 << 20)).toFixed(2)} MB`;
}

export function SimulatorPanel({
  visible,
  focused,
  projectPath,
}: SimulatorPanelProps) {
  const [workspace, setWorkspace] = useState<SimulatorWorkspace | null>(null);
  const [devices, setDevices] = useState<SimulatorDevice[]>([]);
  const [selected, setSelected] = useState<string>("");
  const [profile, setProfile] = useState("balanced");
  const [keepFeatures, setKeepFeatures] = useState<string[]>([
    "push",
    "universal-links",
    "storekit",
  ]);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [frame, setFrame] = useState<FramePayload | null>(null);
  const [slim, setSlim] = useState<SimulatorSlimStatus | null>(null);
  const slimLabel = slim?.profile ?? profile;
  const [resources, setResources] = useState<SimulatorResources | null>(null);
  const [doctor, setDoctor] = useState<SimulatorDoctorReport | null>(null);
  const [logs, setLogs] = useState<string>("");
  const [showLogs, setShowLogs] = useState(false);
  const [permissions, setPermissions] = useState<SimulatorPermissionStatus | null>(
    null,
  );
  const [config, setConfig] = useState<SimulatorProjectConfig | null>(null);
  const [, setDisplay] = useState<SimulatorDisplayStatus | null>(null);
  const stage = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await simulatorWorkspace();
      setWorkspace(next);
      setDevices(next.devices);
      setPermissions(next.permissions);
      setDisplay(next.display);
      setSelected((current) => {
        if (current && next.devices.some((device) => device.udid === current)) {
          return current;
        }
        return next.devices[0]?.udid ?? "";
      });
    } catch (cause: unknown) {
      setError((current) => current ?? errorMessage(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => void refresh(), 4000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    void simulatorLoadConfig(projectPath)
      .then((next) => {
        setConfig(next);
        setProfile(next.profile || "balanced");
        if (next.keepFeatures.length > 0) setKeepFeatures(next.keepFeatures);
      })
      .catch(() => undefined);
  }, [projectPath]);

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    void listen<FramePayload>("simulator-frame", (event) => {
      setFrame(event.payload);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  const current = devices.find((device) => device.udid === selected) ?? null;

  useEffect(() => {
    const apply = () => {
      if (!visible) {
        void simulatorDisplaySetPolicy("hidden");
        return;
      }
      if (document.hidden || !focused) {
        void simulatorDisplaySetPolicy("unfocused");
        return;
      }
      void simulatorDisplaySetPolicy("idle");
    };
    apply();
    const onVis = () => apply();
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("blur", onVis);
    window.addEventListener("focus", onVis);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("blur", onVis);
      window.removeEventListener("focus", onVis);
    };
  }, [visible, focused]);

  const run = useCallback(
    async (work: () => Promise<void>) => {
      setBusy(true);
      setError(null);
      try {
        await work();
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      } finally {
        setBusy(false);
        setStatus(null);
      }
    },
    [],
  );

  const bootAndShow = useCallback(() => {
    void run(async () => {
      let udid = selected || devices[0]?.udid;
      if (!udid) {
        setStatus("Creating an iPhone simulator…");
        const created = await simulatorEnsureDevice();
        udid = created.udid;
        setSelected(udid);
        setDevices((current) =>
          current.some((device) => device.udid === created.udid)
            ? current
            : [created, ...current],
        );
      } else if (!selected) {
        setSelected(udid);
      }
      setStatus("Booting simulator…");
      await simulatorBoot(udid);
      setStatus("Showing device…");
      try {
        const shot = await simulatorSnapshot(udid);
        setFrame(shot);
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
      try {
        setDisplay(await simulatorDisplayStart(udid));
      } catch (cause: unknown) {
        setError((current) => current ?? errorMessage(cause));
      }
      try {
        await simulatorRecordBaseline(udid);
      } catch {
        // Baseline is best-effort on a first boot.
      }
      setStatus("Slimming background services…");
      try {
        setSlim(
          await simulatorSlimEnable({
            udid,
            profile,
            keepFeatures: profile === "custom" ? keepFeatures : [],
            noReboot: true,
          }),
        );
        setSlim(await simulatorSlimStatus(udid, profile));
        if (config?.requires.length) {
          setDoctor(await simulatorSlimDoctor(udid, config.requires, profile));
        }
        setResources(await simulatorResources(udid));
      } catch (cause: unknown) {
        setError((current) => current ?? errorMessage(cause));
      }
      setStatus(null);
      await refresh();
    });
  }, [selected, devices, profile, keepFeatures, config, run, refresh]);

  const point = useCallback((event: React.PointerEvent) => {
    const box = stage.current?.getBoundingClientRect();
    if (!box) return { x: 0, y: 0, w: 1, h: 1 };
    return {
      x: event.clientX - box.left,
      y: event.clientY - box.top,
      w: box.width,
      h: box.height,
    };
  }, []);

  const onPointerDown = useCallback(
    (event: React.PointerEvent) => {
      if (!selected) return;
      const at = point(event);
      drag.current = { x: at.x, y: at.y };
      void simulatorDisplaySetPolicy("interactive");
      event.currentTarget.setPointerCapture(event.pointerId);
    },
    [point, selected],
  );

  const onPointerUp = useCallback(
    (event: React.PointerEvent) => {
      if (!selected || drag.current === null) return;
      const at = point(event);
      const start = drag.current;
      drag.current = null;
      const dx = at.x - start.x;
      const dy = at.y - start.y;
      const captureWidth = frame?.width ?? at.w;
      const captureHeight = frame?.height ?? at.h;
      if (Math.hypot(dx, dy) < 6) {
        void simulatorInput({
          udid: selected,
          input: { kind: "tap", x: at.x, y: at.y },
          viewWidth: at.w,
          viewHeight: at.h,
          captureWidth,
          captureHeight,
        });
      } else {
        void simulatorInput({
          udid: selected,
          input: {
            kind: "drag",
            fromX: start.x,
            fromY: start.y,
            toX: at.x,
            toY: at.y,
            durationMs: 280,
          },
          viewWidth: at.w,
          viewHeight: at.h,
          captureWidth,
          captureHeight,
        });
      }
      void simulatorDisplaySetPolicy("idle");
    },
    [frame, point, selected],
  );

  const setupIncomplete =
    permissions !== null &&
    (!permissions.xcode ||
      !permissions.iosRuntime ||
      !permissions.screenRecording ||
      !permissions.accessibility);

  return (
    <div className="sim">
      <div className="sim__bar">
        <select
          className="sim__select"
          value={selected}
          onChange={(event) => setSelected(event.target.value)}
          aria-label="Simulator"
        >
          {devices.length === 0 ? (
            <option value="">No iOS simulators</option>
          ) : (
            devices.map((device) => (
              <option key={device.udid} value={device.udid}>
                {device.name} · iOS {device.osVersion}
              </option>
            ))
          )}
        </select>
        <span
          className={
            current?.state === "Booted" ? "sim__state sim__state--on" : "sim__state"
          }
        >
          {current?.state ?? "—"}
        </span>
        <span className="sim__metrics">{slimLabel}</span>
        <select
          className="sim__select sim__select--profile"
          value={profile}
          onChange={(event) => setProfile(event.target.value)}
          aria-label="Slim profile"
        >
          <option value="balanced">Balanced</option>
          <option value="maximum-savings">Maximum Savings</option>
          <option value="custom">Custom</option>
        </select>
        <span className="sim__spacer" />
        {resources ? (
          <span className="sim__metrics">
            RAM {formatBytes(resources.measurement.bytes)} · CPU{" "}
            {resources.measurement.cpuPercent.toFixed(1)}%
          </span>
        ) : null}
      </div>

      {error ? <p className="sim__error">{error}</p> : null}
      {status ? <p className="sim__warn">{status}</p> : null}

      {setupIncomplete ? (
        <div className="sim__setup">
          <p>Simulator Workspace needs these before it can embed a device.</p>
          <ul>
            <PermissionRow
              label="Screen Recording"
              ok={permissions?.screenRecording === true}
            />
            <PermissionRow
              label="Accessibility"
              ok={permissions?.accessibility === true}
            />
            <PermissionRow label="Xcode" ok={permissions?.xcode === true} />
            <PermissionRow
              label="iOS Runtime"
              ok={permissions?.iosRuntime === true}
            />
          </ul>
          <Button
            compact
            onClick={() =>
              void simulatorRequestPermissions().then(setPermissions)
            }
          >
            Request permissions
          </Button>
        </div>
      ) : null}

      {profile === "maximum-savings" ? (
        <p className="sim__warn">
          Maximum Savings may disable push, StoreKit, Spotlight, universal links,
          Photos, Contacts, and Calendar.
        </p>
      ) : null}

      {profile === "custom" && workspace ? (
        <div className="sim__caps">
          {workspace.features.map((feature) => {
            const on = keepFeatures.includes(feature.id);
            return (
              <label key={feature.id}>
                <input
                  type="checkbox"
                  checked={on}
                  onChange={() => {
                    setKeepFeatures((current) =>
                      on
                        ? current.filter((id) => id !== feature.id)
                        : [...current, feature.id],
                    );
                  }}
                />
                {feature.name}
              </label>
            );
          })}
        </div>
      ) : null}

      <div
        ref={stage}
        className="sim__stage"
        onPointerDown={onPointerDown}
        onPointerUp={onPointerUp}
        tabIndex={0}
        onKeyDown={(event) => {
          if (!selected) return;
          if (event.key.length === 1 && !event.metaKey && !event.ctrlKey) {
            void simulatorInput({
              udid: selected,
              input: { kind: "text", value: event.key },
            });
          }
        }}
      >
        {frame ? (
          <img
            className="sim__frame"
            alt="iOS Simulator"
            draggable={false}
            src={`data:${frame.mimeType};base64,${frame.imageBase64}`}
          />
        ) : (
          <p className="sim__empty">
            {status ??
              workspace?.reason ??
              "Boot a slim simulator to show the device beside your code."}
          </p>
        )}
      </div>

      {doctor && !doctor.ok ? (
        <div className="sim__doctor">
          <h3>Simulator Compatibility</h3>
          <ul>
            {doctor.features.map((feature) => (
              <li key={feature.id}>
                {feature.ok ? "✓" : "✕"} {feature.name}
                {!feature.ok ? ` — disabled by ${doctor.profile}` : ""}
              </li>
            ))}
          </ul>
        </div>
      ) : null}

      {resources?.comparison.before ? (
        <div className="sim__compare">
          <div>
            <span>Before</span>
            <strong>{formatBytes(resources.comparison.before.bytes)}</strong>
          </div>
          <div>
            <span>FlagForge AI Slim</span>
            <strong>{formatBytes(resources.measurement.bytes)}</strong>
          </div>
          <div>
            <span>Saved</span>
            <strong>
              {resources.comparison.savedBytes
                ? formatBytes(resources.comparison.savedBytes)
                : "—"}
            </strong>
          </div>
        </div>
      ) : null}

      {showLogs ? <pre className="sim__logs">{logs || "No logs yet."}</pre> : null}

      <div className="sim__controls">
        <button type="button" disabled={busy} onClick={bootAndShow}>
          {busy ? status ?? "Running…" : "Run"}
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              await simulatorInput({ udid: selected, input: { kind: "home" } });
            })
          }
        >
          Home
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              await simulatorInput({
                udid: selected,
                input: { kind: "rotate", orientation: "right" },
              });
            })
          }
        >
          Rotate
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              await simulatorTakeScreenshot(selected);
            })
          }
        >
          Screenshot
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              setLogs(await simulatorLogs(selected));
              setShowLogs(true);
            })
          }
        >
          Logs
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              await simulatorDisplayStop();
              await simulatorShutdown(selected);
              await refresh();
            })
          }
        >
          Restart
        </button>
        <button
          type="button"
          disabled={busy || !selected}
          onClick={() =>
            void run(async () => {
              await simulatorSlimDisable(selected);
              setSlim(await simulatorSlimStatus(selected, "stock"));
              setResources(await simulatorResources(selected));
            })
          }
        >
          Restore Standard
        </button>
        <button
          type="button"
          className="sim__icon"
          title="Refresh"
          aria-label="Refresh"
          onClick={() => void refresh()}
        >
          <RefreshIcon size={14} />
        </button>
      </div>
    </div>
  );
}

function PermissionRow({ label, ok }: { label: string; ok: boolean }) {
  return (
    <li>
      {ok ? <CheckIcon size={14} /> : <AlertIcon size={14} />} {label}{" "}
      {ok ? "✓" : "—"}
    </li>
  );
}
