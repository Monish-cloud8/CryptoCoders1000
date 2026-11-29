import { PlugIcon, RefreshIcon } from "../components/Icons";
import { PluginsPanel } from "../components/settings/PluginsPanel";
import { useRuntimes } from "../workspace/useRuntimes";

/**
 * The full-page plugins destination: every service FlagForge AI's agents can
 * act through, connected here once and then available to supported CLIs.
 *
 * The connect experience is the one component — the settings section renders
 * this same panel — so a plugin connected on either screen is connected
 * everywhere. Detection comes from the shared runtime hook, so the per-CLI
 * runtime list can never name an agent this machine does not have.
 */
export function Plugins() {
  const runtimes = useRuntimes();

  return (
    <div className="plugins">
      <header className="plugins__header">
        <div>
          <p className="plugins__eyebrow">Agent services</p>
          <h1>Plugins</h1>
          <p className="plugins__intro">
            Connect the accounts and services your agents act through. Each one
            connects once to FlagForge AI and works with every supported agent.
          </p>
        </div>
        <button
          type="button"
          className="plugins__refresh"
          onClick={runtimes.refresh}
          disabled={runtimes.loading}
        >
          <RefreshIcon size={14} />
          Refresh agents
        </button>
      </header>

      <div className="plugins__body">
        <PluginsPanel
          runtimes={runtimes.runtimes ?? []}
          loading={runtimes.loading}
          error={runtimes.error}
          onRefreshRuntimes={runtimes.refresh}
        />
      </div>

      <footer className="plugins__foot">
        <PlugIcon size={14} />
        <span>
          Credentials live in your OS secure credential store. At launch, connected plugins reach
          CLIs through one MCP config; secret values ride the process
          environment and are never written into any engine&apos;s configuration.
        </span>
      </footer>
    </div>
  );
}
