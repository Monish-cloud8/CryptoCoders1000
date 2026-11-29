import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import packageJson from "../../package.json";
import { Button } from "../components/Button";
import { Mark } from "../components/Mark";
import { PackageIcon } from "../components/Icons";
import { VersionDetails } from "../components/updates/UpdateDetails";
import { isTauriDesktop } from "../workspace/updater";

const RELEASES_URL = "https://github.com/Monish-cloud8/CryptoCoders1000/releases";

export function Updates() {
  const desktop = isTauriDesktop();
  const [error, setError] = useState<string | null>(null);

  const openReleases = async () => {
    if (!desktop) {
      window.open(RELEASES_URL, "_blank", "noopener,noreferrer");
      return;
    }
    setError(null);
    try {
      await openUrl(RELEASES_URL);
    } catch {
      setError("Could not open GitHub Releases.");
    }
  };

  return (
    <div className="updates">
      <header className="updates__header">
        <h1>Updates</h1>
      </header>
      <section className="updates__panel" aria-label="ProofStack releases">
        <div className="updates__identity">
          <Mark size={72} variant="container" />
          <div className="updates__product">
            <h2>ProofStack</h2>
          </div>
          <VersionDetails version={packageJson.version} preview={!desktop} />
        </div>
        <div className="updates__status">
          <div className="updates__status-copy">
            <h3>Desktop downloads</h3>
            <p>Get the latest public build and release notes on GitHub.</p>
          </div>
          <div className="updates__actions">
            <Button className="updates__primary" icon={<PackageIcon size={16} />} onClick={() => void openReleases()}>
              View releases
            </Button>
          </div>
          {error ? <p className="updates__error" role="alert">{error}</p> : null}
        </div>
      </section>
    </div>
  );
}
