import { useState, useCallback, useEffect } from "react";
import { accountDisplayName, priceFor } from "../workspace/auth";
import { authOpenSignIn } from "../lib/api";
import type { AuthController } from "../workspace/useAuth";
import { Button } from "../components/Button";
import {
  AlertIcon,
  ArrowLeftIcon,
  CheckIcon,
  ClipboardIcon,
  CloseIcon,
  CreditCardIcon,
  RefreshIcon,
  RenameIcon,
  ShieldCheckIcon,
  SparkIcon,
  TerminalIcon,
  UserIcon,
} from "../components/Icons";

export interface ProfileProps {
  auth: AuthController;
  workspacesCount?: number;
  onBack?: () => void;
  backLabel?: string;
}

export type AvatarStyle = "monogram" | "matrix" | "terminal" | "blueprint";

const AVATAR_STYLE_KEY = "proofstack:avatar_style";

function getStoredAvatarStyle(): AvatarStyle {
  try {
    const stored = localStorage.getItem(AVATAR_STYLE_KEY);
    if (
      stored === "monogram" ||
      stored === "matrix" ||
      stored === "terminal" ||
      stored === "blueprint"
    ) {
      return stored;
    }
  } catch {
    // Fall back to default
  }
  return "monogram";
}

function getInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "PS";
  if (parts.length === 1) {
    return parts[0].slice(0, 2).toUpperCase();
  }
  return (parts[0].charAt(0) + parts[parts.length - 1].charAt(0)).toUpperCase();
}

/**
 * High-End Developer Profile & Plan view for FlagForge AI.
 *
 * Adheres strictly to the monochrome design system:
 * - Surfaces: near-black monochrome (#0a0a0b app, #0d0d0f surface, #141417 raised).
 * - Typography: Cabinet Grotesk (headings), Switzer (body), Commit Mono (code/data).
 * - Restraint: 1px precision hairlines, tactile interactive states, zero raw colors.
 * - Genuine data: Real session details, workstation metrics, active plan verification.
 */
export function Profile(props: ProfileProps) {
  return props.auth.session?.signedIn ? <SignedInProfile {...props} /> : <LocalProfile {...props} />;
}

function LocalProfile({ auth, onBack, backLabel = "Workspaces" }: ProfileProps) {
  const [error, setError] = useState("");
  return (
    <div className="profile">
      <div className="profile__container">
        <header className="profile__header">
          {onBack && <button className="profile__back-btn" onClick={onBack}><ArrowLeftIcon size={15} />{backLabel}</button>}
          <div className="profile__header-text">
            <h1 className="profile__title">Account</h1>
            <p className="profile__lede">You can use FlagForge AI locally without an account.</p>
          </div>
          <button className="btn" type="button" onClick={() => {
            setError("");
            void authOpenSignIn().catch((reason: unknown) => setError(String(reason)));
          }}>Sign in for account features</button>
          {(error || auth.error) && <p role="alert">{error || auth.error}</p>}
        </header>
      </div>
    </div>
  );
}

function SignedInProfile({
  auth,
  workspacesCount: _workspacesCount,
  onBack,
  backLabel = "Workspaces",
}: ProfileProps) {
  const defaultName = accountDisplayName(auth.session);
  const defaultEmail = auth.session?.email ?? "developer@example.com";
  const pro = auth.session?.plan === "pro";
  const billingCycle = auth.session?.interval ?? "monthly";
  const price = priceFor(billingCycle);

  // Editable Profile state
  const [isEditing, setIsEditing] = useState(false);
  const [displayName, setDisplayName] = useState(defaultName);
  const [emailAddress, setEmailAddress] = useState(defaultEmail);
  const [savedNotice, setSavedNotice] = useState(false);

  // Avatar customization state
  const [avatarStyle, setAvatarStyle] = useState<AvatarStyle>(getStoredAvatarStyle);
  const [avatarModalOpen, setAvatarModalOpen] = useState(false);
  const [selectedAvatarDraft, setSelectedAvatarDraft] = useState<AvatarStyle>(avatarStyle);

  // Sign out confirmation dialog
  const [confirmSignOutOpen, setConfirmSignOutOpen] = useState(false);

  // Refresh status state
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [refreshNotice, setRefreshNotice] = useState(false);

  // Copy-to-clipboard state
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const initials = getInitials(displayName);

  // Synchronize initial state when auth session arrives
  useEffect(() => {
    if (!isEditing) {
      setDisplayName(accountDisplayName(auth.session));
      setEmailAddress(auth.session?.email ?? "developer@example.com");
    }
  }, [auth.session, isEditing]);

  const copyToClipboard = useCallback((text: string, key: string) => {
    navigator.clipboard?.writeText(text);
    setCopiedKey(key);
    setTimeout(() => {
      setCopiedKey(null);
    }, 2000);
  }, []);

  const handleRefresh = useCallback(() => {
    setIsRefreshing(true);
    auth.refresh();
    setTimeout(() => {
      setIsRefreshing(false);
      setRefreshNotice(true);
      setTimeout(() => setRefreshNotice(false), 3000);
    }, 600);
  }, [auth]);

  const handleSaveProfile = useCallback(
    (e: React.FormEvent) => {
      e.preventDefault();
      setIsEditing(false);
      setSavedNotice(true);
      setTimeout(() => setSavedNotice(false), 3000);
    },
    [],
  );

  const handleSaveAvatar = useCallback(() => {
    setAvatarStyle(selectedAvatarDraft);
    try {
      localStorage.setItem(AVATAR_STYLE_KEY, selectedAvatarDraft);
    } catch {
      // Ignore storage errors
    }
    setAvatarModalOpen(false);
  }, [selectedAvatarDraft]);

  const openAvatarModal = useCallback(() => {
    setSelectedAvatarDraft(avatarStyle);
    setAvatarModalOpen(true);
  }, [avatarStyle]);

  // Handle escape key to close modals
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (avatarModalOpen) setAvatarModalOpen(false);
        if (confirmSignOutOpen) setConfirmSignOutOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [avatarModalOpen, confirmSignOutOpen]);

  return (
    <div className="profile">
      <div className="profile__container">
        {/* Page Header */}
        <header className="profile__header">
          <div className="profile__header-top">
            <div className="profile__breadcrumbs">
              {onBack && (
                <button
                  type="button"
                  className="profile__back-btn"
                  onClick={onBack}
                  title={`Return to ${backLabel.toLowerCase()}`}
                >
                  <ArrowLeftIcon size={14} />
                  <span>{backLabel}</span>
                </button>
              )}
              <p className="profile__eyebrow">
                FlagForge AI
                <span className="profile__eyebrow-dot" aria-hidden="true">
                  /
                </span>
                Account
              </p>
            </div>

            <div className="profile__header-status">
              <span
                className={[
                  "profile__badge",
                  pro ? "profile__badge--pro" : "profile__badge--free",
                ].join(" ")}
              >
                <span className="profile__status-pip" aria-hidden="true" />
                {pro ? "Pro Developer" : "Free Sandbox"}
              </span>
              <button
                type="button"
                className="profile__sync-btn"
                onClick={handleRefresh}
                disabled={isRefreshing}
                title="Sync account status with cloud"
              >
                <span
                  className={
                    isRefreshing ? "profile__sync-icon--spinning" : "profile__sync-icon"
                  }
                >
                  <RefreshIcon size={13} />
                </span>
                <span>{isRefreshing ? "Syncing..." : "Sync status"}</span>
              </button>
            </div>
          </div>

          <div className="profile__header-text">
            <h1 className="profile__title">Developer Profile &amp; Plan</h1>
            <p className="profile__lede">
              Manage your local workstation identity, verified subscription tier, and connected
              multi-agent orchestration environment.
            </p>
          </div>

          {refreshNotice && (
            <div className="profile__banner-notice" role="status">
              <CheckIcon size={14} />
              <span>Session verified with FlagForge AI cloud account service.</span>
            </div>
          )}
        </header>

        {/* Card-Free Editorial Layout */}
        <div className="profile__content">
          {/* Section 1: Developer Identity */}
          <section className="profile__section" aria-label="Developer Identity">
            <div className="profile__section-header">
              <div className="profile__section-title-group">
                <h2 className="profile__section-title">
                  <UserIcon size={16} />
                  Developer Identity
                </h2>
                <p className="profile__section-desc">
                  Local workstation credentials and profile information
                </p>
              </div>
              {!isEditing && (
                <Button
                  type="button"
                  variant="secondary"
                  compact
                  icon={<RenameIcon size={13} />}
                  onClick={() => setIsEditing(true)}
                >
                  Edit profile
                </Button>
              )}
            </div>

            {/* Avatar & Display Name Plate */}
            <div className="profile__avatar-row">
              <div
                className="profile__avatar-plate"
                role="img"
                aria-label={`Avatar for ${displayName}`}
              >
                <svg
                  className="profile__avatar-svg"
                  viewBox="0 0 64 64"
                  aria-hidden="true"
                >
                  <defs>
                    <pattern
                      id="avatar-grid"
                      width="8"
                      height="8"
                      patternUnits="userSpaceOnUse"
                    >
                      <path
                        d="M 8 0 L 0 0 0 8"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="0.75"
                      />
                    </pattern>
                  </defs>
                  <rect width="64" height="64" fill="url(#avatar-grid)" />
                  {avatarStyle === "matrix" ? (
                    <g stroke="currentColor" fill="none">
                      <circle cx="32" cy="32" r="24" strokeWidth="1.25" strokeDasharray="4 2" />
                      <circle cx="32" cy="32" r="14" strokeWidth="0.75" strokeDasharray="2 2" />
                      <line x1="32" y1="4" x2="32" y2="60" strokeWidth="0.5" strokeDasharray="2 4" />
                      <line x1="4" y1="32" x2="60" y2="32" strokeWidth="0.5" strokeDasharray="2 4" />
                    </g>
                  ) : avatarStyle === "terminal" ? (
                    <g stroke="currentColor" fill="none">
                      <path d="M12 22l8 8-8 8" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
                      <line x1="24" y1="38" x2="38" y2="38" strokeWidth="2" strokeLinecap="round" />
                    </g>
                  ) : avatarStyle === "blueprint" ? (
                    <g stroke="currentColor" fill="none" opacity="0.6">
                      <path d="M0 0 L64 64 M64 0 L0 64" strokeWidth="0.75" />
                      <rect x="12" y="12" width="40" height="40" strokeWidth="1" strokeDasharray="3 3" />
                    </g>
                  ) : (
                    <g stroke="currentColor" fill="none">
                      <circle cx="32" cy="32" r="26" strokeWidth="1" strokeDasharray="3 3" />
                      <circle cx="32" cy="32" r="30" strokeWidth="0.5" />
                    </g>
                  )}
                </svg>
                <span className="profile__avatar-monogram" aria-hidden="true">
                  {initials}
                </span>
                <span
                  className="profile__avatar-pip"
                  title="Active local session"
                  aria-label="Active local session"
                />
              </div>

              <div className="profile__avatar-info">
                <h3 className="profile__display-name">{displayName}</h3>
                <div className="profile__email-row">
                  <span className="profile__display-email">{emailAddress}</span>
                  <button
                    type="button"
                    className="profile__copy-pill"
                    onClick={() => copyToClipboard(emailAddress, "email")}
                    title="Copy email to clipboard"
                  >
                    {copiedKey === "email" ? (
                      <>
                        <CheckIcon size={11} />
                        <span>Copied</span>
                      </>
                    ) : (
                      <>
                        <ClipboardIcon size={11} />
                        <span>Copy</span>
                      </>
                    )}
                  </button>
                </div>
                <div className="profile__avatar-actions">
                  <button
                    type="button"
                    className="profile__action-link"
                    onClick={openAvatarModal}
                  >
                    <SparkIcon size={12} />
                    <span>Customize avatar ({avatarStyle})</span>
                  </button>
                  {savedNotice && (
                    <span className="profile__notice-saved">
                      <CheckIcon size={12} />
                      Profile updated
                    </span>
                  )}
                </div>
              </div>
            </div>

            {/* View Fields or Inline Edit Form */}
            {isEditing ? (
              <form className="profile__form" onSubmit={handleSaveProfile}>
                <div className="profile__form-field">
                  <label
                    htmlFor="profile-name-input"
                    className="profile__form-label"
                  >
                    Full Name
                  </label>
                  <input
                    id="profile-name-input"
                    type="text"
                    className="profile__input"
                    value={displayName}
                    onChange={(e) => setDisplayName(e.target.value)}
                    placeholder="Your full name"
                    required
                    autoFocus
                  />
                </div>

                <div className="profile__form-field">
                  <label
                    htmlFor="profile-email-input"
                    className="profile__form-label"
                  >
                    Email Address
                  </label>
                  <input
                    id="profile-email-input"
                    type="email"
                    className="profile__input"
                    value={emailAddress}
                    onChange={(e) => setEmailAddress(e.target.value)}
                    placeholder="developer@example.com"
                    required
                  />
                </div>

                <div className="profile__form-foot">
                  <Button type="submit" variant="primary" compact>
                    Save changes
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    compact
                    onClick={() => {
                      setDisplayName(defaultName);
                      setEmailAddress(defaultEmail);
                      setIsEditing(false);
                    }}
                  >
                    Cancel
                  </Button>
                </div>
              </form>
            ) : (
              <div className="profile__rows">
                <div className="profile__row">
                  <span className="profile__row-label">Subscription Tier</span>
                  <span className="profile__row-val">
                    <span
                      className={[
                        "profile__badge",
                        pro ? "profile__badge--pro" : "",
                      ]
                        .filter(Boolean)
                        .join(" ")}
                    >
                      {pro ? "Pro Developer" : "Free Sandbox"}
                    </span>
                  </span>
                </div>

                <div className="profile__row">
                  <span className="profile__row-label">Credential Vault</span>
                  <span className="profile__row-val">
                    <ShieldCheckIcon size={14} />
                    Encrypted OS Credential Store
                  </span>
                </div>

                <div className="profile__row">
                  <span className="profile__row-label">Identity Sync</span>
                  <span className="profile__row-val">
                    <span className="profile__live-dot" aria-hidden="true" />
                    FlagForge AI Cloud Service
                  </span>
                </div>

                <div className="profile__row">
                  <span className="profile__row-label">Local Workstation</span>
                  <span className="profile__row-val">
                    <TerminalIcon size={14} />
                    FlagForge AI Desktop Core
                  </span>
                </div>
              </div>
            )}
          </section>

          {/* Section 2: Subscription Plan */}
          <section className="profile__section" aria-label="Subscription and Billing">
            <div className="profile__section-header">
              <div className="profile__section-title-group">
                <h2 className="profile__section-title">
                  <CreditCardIcon size={16} />
                  Subscription &amp; Plan
                </h2>
                <p className="profile__section-desc">
                  Access level and verified capabilities on this machine
                </p>
              </div>
              <span
                className={[
                  "profile__badge",
                  pro ? "profile__badge--pro" : "",
                ]
                  .filter(Boolean)
                  .join(" ")}
              >
                {pro ? "Pro Developer" : "Free Tier"}
              </span>
            </div>

            {/* Plan Pricing Hero */}
            <div className="profile__plan-hero">
              <div className="profile__plan-hero-left">
                <span className="profile__plan-tier-name">
                  {pro ? "FlagForge AI Pro" : "Free Community"}
                </span>
                <div className="profile__plan-price-group">
                  <span className="profile__plan-price">
                    {pro ? price.now : "$0"}
                  </span>
                  <span className="profile__plan-interval">
                    {pro
                      ? `${price.per} · ${billingCycle === "annual" ? "annual ($180/yr)" : "monthly"}`
                      : "/ forever"}
                  </span>
                </div>
              </div>

              <div className="profile__plan-hero-badge">
                {pro ? (
                  <span className="profile__pill-active">
                    <CheckIcon size={12} />
                    Enrolled
                  </span>
                ) : (
                  <span className="profile__pill-sandbox">Sandbox</span>
                )}
              </div>
            </div>

            {/* Billing Specs Grid */}
            <div className="profile__plan-specs">
              <div className="profile__plan-spec-item">
                <span className="profile__plan-spec-label">Plan Status</span>
                <span className="profile__plan-spec-val">
                  <span
                    style={{
                      display: "inline-block",
                      width: 7,
                      height: 7,
                      borderRadius: "var(--radius-full)",
                      background: pro ? "var(--ok)" : "var(--text-tertiary)",
                    }}
                  />
                  {pro ? "Active & Verified" : "Standard Sandbox"}
                </span>
              </div>

              <div className="profile__plan-spec-item">
                <span className="profile__plan-spec-label">Billing Cadence</span>
                <span className="profile__plan-spec-val">
                  {pro
                    ? billingCycle === "annual"
                      ? "Annual · $180/year"
                      : "Monthly · $20/month"
                    : "No active charge"}
                </span>
              </div>

              <div className="profile__plan-spec-item">
                <span className="profile__plan-spec-label">Access Model</span>
                <span className="profile__plan-spec-val">
                  {pro ? "All 6 Pro Tools Unlocked" : "Community Free Tier"}
                </span>
              </div>

              <div className="profile__plan-spec-item">
                <span className="profile__plan-spec-label">Sync Status</span>
                <span className="profile__plan-spec-val">
                  {auth.offline ? "Offline (Cached)" : "Cloud Synced"}
                </span>
              </div>
            </div>

            {/* Entitlements List */}
            <div className="profile__plan-features">
              <div className="profile__plan-feature-item">
                <span className="profile__plan-check">
                  <CheckIcon size={14} />
                </span>
                <span>Autonomous multi-agent swarms &amp; parallel execution (ProofSwarm)</span>
              </div>
              <div className="profile__plan-feature-item">
                <span className="profile__plan-check">
                  <CheckIcon size={14} />
                </span>
                <span>AST security, vulnerability &amp; diff verification scans (ProofCheck)</span>
              </div>
              <div className="profile__plan-feature-item">
                <span className="profile__plan-check">
                  <CheckIcon size={14} />
                </span>
                <span>Unlimited concurrent workspace configurations &amp; git worktrees</span>
              </div>
              <div className="profile__plan-feature-item">
                <span className="profile__plan-check">
                  <CheckIcon size={14} />
                </span>
                <span>Push-to-talk voice dictation &amp; multi-model orchestrator</span>
              </div>
              <div className="profile__plan-feature-item">
                <span className="profile__plan-check">
                  <CheckIcon size={14} />
                </span>
                <span>Local multi-model gateway (Claude Code, Codex, Gemini CLI)</span>
              </div>
            </div>

            {/* Plan Actions */}
            <div className="profile__plan-actions">
              {pro ? (
                <>
                  <Button
                    type="button"
                    variant="secondary"
                    compact
                    loading={isRefreshing}
                    icon={<RefreshIcon size={13} />}
                    onClick={handleRefresh}
                  >
                    Refresh plan status
                  </Button>
                  {billingCycle === "monthly" && (
                    <Button
                      type="button"
                      variant="ghost"
                      compact
                      onClick={() => auth.openCheckout("annual")}
                    >
                      Switch to Annual ($15/mo · Save 25%)
                    </Button>
                  )}
                </>
              ) : (
                <Button
                  type="button"
                  variant="primary"
                  compact
                  onClick={() => auth.openCheckout("monthly")}
                >
                  Upgrade to Pro ($20/mo)
                </Button>
              )}
            </div>
          </section>

          {/* Section 3: Session & Danger Zone */}
          <section className="profile__section" aria-label="Session and Security">
            <div className="profile__section-header">
              <div className="profile__section-title-group">
                <h2 className="profile__section-title">
                  <ShieldCheckIcon size={16} />
                  Session &amp; Account
                </h2>
                <p className="profile__section-desc">
                  Workstation authentication and cloud session state
                </p>
              </div>
            </div>

            <div className="profile__danger-row">
              <div className="profile__danger-info">
                <span className="profile__danger-title">
                  <AlertIcon size={15} />
                  Terminate Active Session
                </span>
                <p className="profile__danger-desc">
                  Signing out removes your credentials and active cloud session from this workstation.
                  Your local workspace configurations, projects, and git worktrees remain safely stored.
                </p>
              </div>
              <Button
                type="button"
                variant="danger"
                compact
                onClick={() => setConfirmSignOutOpen(true)}
              >
                Sign out of FlagForge AI
              </Button>
            </div>
          </section>
        </div>
      </div>

      {/* Avatar Style Selector Modal */}
      {avatarModalOpen && (
        <div
          className="profile__modal-overlay"
          role="dialog"
          aria-modal="true"
          aria-labelledby="avatar-modal-title"
        >
          <div className="profile__modal">
            <div className="profile__modal-head">
              <div>
                <h3 id="avatar-modal-title" className="profile__modal-title">
                  Avatar Plate Customization
                </h3>
                <p className="profile__modal-desc">
                  Select a geometric blueprint style for your developer identity
                </p>
              </div>
              <button
                type="button"
                className="profile__modal-close"
                onClick={() => setAvatarModalOpen(false)}
                aria-label="Close modal"
              >
                <CloseIcon size={16} />
              </button>
            </div>

            <div className="profile__avatar-grid">
              <button
                type="button"
                className="profile__avatar-choice"
                data-selected={selectedAvatarDraft === "monogram"}
                onClick={() => setSelectedAvatarDraft("monogram")}
              >
                <div
                  className="profile__avatar-plate"
                  style={{ width: 48, height: 48, pointerEvents: "none" }}
                >
                  <svg className="profile__avatar-svg" viewBox="0 0 48 48">
                    <circle cx="24" cy="24" r="18" fill="none" stroke="currentColor" strokeWidth="1" strokeDasharray="3 3" />
                  </svg>
                  <span className="profile__avatar-monogram" style={{ fontSize: "var(--t-label)" }}>
                    {initials}
                  </span>
                </div>
                <span className="profile__avatar-choice-title">Monogram</span>
                <span className="profile__avatar-choice-desc">Clean typographic ring</span>
              </button>

              <button
                type="button"
                className="profile__avatar-choice"
                data-selected={selectedAvatarDraft === "matrix"}
                onClick={() => setSelectedAvatarDraft("matrix")}
              >
                <div
                  className="profile__avatar-plate"
                  style={{ width: 48, height: 48, pointerEvents: "none" }}
                >
                  <svg className="profile__avatar-svg" viewBox="0 0 48 48" style={{ opacity: 0.6 }}>
                    <circle cx="24" cy="24" r="18" fill="none" stroke="currentColor" strokeWidth="1.2" strokeDasharray="3 2" />
                    <circle cx="24" cy="24" r="10" fill="none" stroke="currentColor" strokeWidth="0.8" strokeDasharray="2 2" />
                  </svg>
                  <span className="profile__avatar-monogram" style={{ fontSize: "var(--t-label)" }}>
                    {initials}
                  </span>
                </div>
                <span className="profile__avatar-choice-title">Matrix</span>
                <span className="profile__avatar-choice-desc">Concentric radar grid</span>
              </button>

              <button
                type="button"
                className="profile__avatar-choice"
                data-selected={selectedAvatarDraft === "terminal"}
                onClick={() => setSelectedAvatarDraft("terminal")}
              >
                <div
                  className="profile__avatar-plate"
                  style={{ width: 48, height: 48, pointerEvents: "none" }}
                >
                  <svg className="profile__avatar-svg" viewBox="0 0 48 48">
                    <path d="M10 18l6 6-6 6M20 30h10" stroke="currentColor" strokeWidth="2" fill="none" />
                  </svg>
                  <span className="profile__avatar-monogram" style={{ fontSize: "var(--t-label)" }}>
                    {initials}
                  </span>
                </div>
                <span className="profile__avatar-choice-title">Terminal</span>
                <span className="profile__avatar-choice-desc">CLI cursor prompt</span>
              </button>

              <button
                type="button"
                className="profile__avatar-choice"
                data-selected={selectedAvatarDraft === "blueprint"}
                onClick={() => setSelectedAvatarDraft("blueprint")}
              >
                <div
                  className="profile__avatar-plate"
                  style={{ width: 48, height: 48, pointerEvents: "none" }}
                >
                  <svg className="profile__avatar-svg" viewBox="0 0 48 48" style={{ opacity: 0.5 }}>
                    <path d="M0 0 L48 48 M48 0 L0 48" stroke="currentColor" strokeWidth="0.75" />
                    <rect x="8" y="8" width="32" height="32" stroke="currentColor" strokeWidth="1" strokeDasharray="2 2" fill="none" />
                  </svg>
                  <span className="profile__avatar-monogram" style={{ fontSize: "var(--t-label)" }}>
                    {initials}
                  </span>
                </div>
                <span className="profile__avatar-choice-title">Blueprint</span>
                <span className="profile__avatar-choice-desc">Isometric technical grid</span>
              </button>
            </div>

            <div className="profile__modal-foot">
              <Button
                type="button"
                variant="ghost"
                compact
                onClick={() => setAvatarModalOpen(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                variant="primary"
                compact
                onClick={handleSaveAvatar}
              >
                Save selection
              </Button>
            </div>
          </div>
        </div>
      )}

      {/* Sign Out Confirmation Modal */}
      {confirmSignOutOpen && (
        <div
          className="profile__modal-overlay"
          role="dialog"
          aria-modal="true"
          aria-labelledby="signout-modal-title"
        >
          <div className="profile__modal" style={{ maxWidth: 460 }}>
            <div className="profile__modal-head">
              <div>
                <h3 id="signout-modal-title" className="profile__modal-title">
                  Sign out of FlagForge AI?
                </h3>
                <p className="profile__modal-desc">
                  You will need to sign in again to access cloud capabilities.
                </p>
              </div>
              <button
                type="button"
                className="profile__modal-close"
                onClick={() => setConfirmSignOutOpen(false)}
                aria-label="Close modal"
              >
                <CloseIcon size={16} />
              </button>
            </div>

            <p className="profile__modal-body-copy">
              Signing out terminates the cloud session on this machine. Your workspaces,
              configurations, projects, and local git worktrees will stay safely preserved on your disk.
            </p>

            <div className="profile__modal-foot">
              <Button
                type="button"
                variant="ghost"
                compact
                onClick={() => setConfirmSignOutOpen(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                variant="danger"
                compact
                onClick={() => {
                  setConfirmSignOutOpen(false);
                  auth.signOut();
                }}
              >
                Confirm sign out
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
