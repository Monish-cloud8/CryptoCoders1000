import { TokenActivity } from "../components/dashboard/TokenActivity";
import type { TokenActivityState } from "../workspace/useTokenActivity";

/** Desktop-wide token usage, kept separate from account/profile settings. */
export function Dashboard({ activity }: { activity: TokenActivityState }) {
  return (
    <div className="dashboard">
      <TokenActivity
        snapshot={activity.snapshot}
        loading={activity.loading}
        error={activity.error}
        onRefresh={activity.refresh}
      />
    </div>
  );
}
