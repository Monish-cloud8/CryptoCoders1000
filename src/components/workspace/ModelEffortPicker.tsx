import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { AgentIcon } from "../AgentIcon";
import {
  CheckIcon,
  ChevronIcon,
  ChevronsUpDownIcon,
  LightningIcon,
  SearchIcon,
} from "../Icons";
import {
  iconKeyForModelOrProvider,
  type EffortOption,
  type ModelOption,
} from "../../workspace/modelCatalog";

/**
 * When a provider reports no efforts of its own the composer still offers the
 * ladder the CLIs understand, now as a dropdown list instead of a slider.
 */
const FALLBACK_EFFORTS: ReadonlyArray<EffortOption> = [
  { id: "low", label: "Low" },
  { id: "medium", label: "Medium" },
  { id: "high", label: "High" },
  { id: "max", label: "Max" },
];

/** What each effort level buys, in one short line for the dropdown rows. */
const EFFORT_HINTS: Readonly<Record<string, string>> = {
  "": "Let the CLI choose",
  low: "Fastest · routine work",
  medium: "Balanced · everyday tasks",
  high: "Deeper reasoning · hard problems",
  xhigh: "Extended thinking · complex work",
  max: "Maximum depth · slowest",
};

/** Models are searched rather than scrolled once a provider's list gets long. */
const SEARCH_THRESHOLD = 8;

function prettyEffortName(options: ReadonlyArray<EffortOption>, id: string): string {
  const match = options.find((option) => option.id === id);
  const raw = match?.label ?? id;
  if (raw.length === 0) return options[0]?.label ?? "Default";
  if (raw === "Default effort" || raw === "Default model") return "Default";
  if (raw === "xhigh" || raw === "Xhigh") return "Extra high";
  return raw.charAt(0).toUpperCase() + raw.slice(1);
}

function effortHint(id: string): string {
  const hint = EFFORT_HINTS[id];
  if (hint !== undefined) return hint;
  return "Provider effort level";
}

/**
 * The catalog's placeholder for "the CLI's own choice" reads as an option
 * name in a list; the picker spells it the way a person would.
 */
function modelDisplayName(label: string): string {
  return label === "Default model" || label === "Codex default" ? "Default" : label;
}

function providerDisplayName(providerId: string): string {
  const p = providerId.toLowerCase();
  if (p.includes("codex") || p.includes("openai") || p.includes("chatgpt")) return "Codex";
  if (p.includes("claude") || p.includes("anthropic")) return "Claude";
  if (p.includes("opencode")) return "OpenCode";
  if (p.includes("gemini") || p.includes("google")) return "Gemini";
  if (p.includes("cursor")) return "Cursor";
  if (p.includes("copilot")) return "Copilot";
  if (p.includes("droid") || p.includes("factory")) return "Droid";
  if (p.includes("grok")) return "Grok";
  if (p.includes("kimi") || p.includes("moonshot")) return "Kimi";
  if (p.includes("deepseek")) return "DeepSeek";
  if (p.includes("mistral")) return "Mistral";
  if (p.includes("qwen")) return "Qwen";
  return providerId;
}

export type ModelEffortPickerProps = {
  providerId: string;
  modelId: string;
  modelOptions: ReadonlyArray<ModelOption>;
  onModel: (modelId: string) => void;
  effort: string;
  effortOptions: ReadonlyArray<EffortOption>;
  onEffort: (effort: string) => void;
  /** The full model label, e.g. `Automatic · GPT-5.6 Luna`. */
  modelLabel: string;
  /** The bare model name for the effort panel's caption. Defaults to `modelLabel`. */
  modelName?: string;
  /** Where the panel opens from its trigger. */
  placement?: "up" | "down";
  /**
   * How the trigger is drawn: `pills` sits in a composer footer, `rows` draws
   * labelled selects for a settings pane.
   */
  variant?: "pills" | "rows";
  /** Hides the model name in the pill where the provider offers no list. */
  showModelTrigger?: boolean;
  /** Tooltip for a provider that has no model list of its own to offer. */
  staticTitle?: string;
  /** What a model change does right now, for the trigger's tooltip. */
  modelTitle?: string;
  /** What an effort change does right now, for the trigger's tooltip. */
  effortTitle?: string;
  disabled?: boolean;
  className?: string;
};

/**
 * How an agent thinks: the model it runs and the reasoning effort it spends.
 *
 * Two professional dropdowns side by side — a model menu filtered to the
 * active provider's own list, then an effort menu for the chosen model. Each
 * menu names its choice with a checkmark, a per-row hint, and a search field
 * once the list gets long. No sliders: both decisions read as menus.
 */
export function ModelEffortPicker({
  providerId,
  modelId,
  modelOptions,
  onModel,
  effort,
  effortOptions,
  onEffort,
  modelLabel,
  modelName,
  placement = "up",
  variant = "pills",
  showModelTrigger = true,
  staticTitle,
  modelTitle,
  effortTitle,
  disabled = false,
  className,
}: ModelEffortPickerProps) {
  const container = useRef<HTMLDivElement>(null);
  const searchField = useRef<HTMLInputElement>(null);
  const modelTrigger = useRef<HTMLButtonElement>(null);
  const effortTrigger = useRef<HTMLButtonElement>(null);
  const menuNode = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState<"model" | "effort" | null>(null);
  const [search, setSearch] = useState("");
  /**
   * The floating menu's viewport coordinates. The menus portal to
   * `document.body` so no scroll container between the composer and the page
   * — the footer's horizontal scroller in particular — can slice them off.
   */
  const [menuPos, setMenuPos] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    width: number;
  } | null>(null);
  const [menuDir, setMenuDir] = useState<"up" | "down">(placement);

  // A composer always offers the ladder the CLIs understand; a settings row
  // states only what the chosen model really supports, and nothing otherwise.
  const efforts =
    effortOptions.length > 0
      ? effortOptions
      : variant === "pills"
        ? FALLBACK_EFFORTS
        : [];
  const showEffort = efforts.length > 0;
  const modelSelectable = modelOptions.length > 0;
  const providerName = providerDisplayName(providerId);

  // The catalog's leading placeholder ("Default model") is drawn as the
  // panel's Default section; everything after it is a plain model row.
  const defaultOption =
    modelSelectable && modelOptions[0]?.id === "" ? modelOptions[0] : undefined;
  const modelRows = defaultOption === undefined ? modelOptions : modelOptions.slice(1);

  const visible = useMemo(() => {
    if (search.length === 0) return modelRows;
    const needle = search.toLowerCase();
    return modelRows.filter((option) => option.label.toLowerCase().includes(needle));
  }, [modelRows, search]);

  const close = useCallback(() => {
    setOpen(null);
    setSearch("");
  }, []);

  // A panel that outlives the click that dismissed it reads as a stuck UI.
  // Pointer-downs inside the portalled menu don't count as outside.
  useEffect(() => {
    if (open === null) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target instanceof Node ? event.target : null;
      if (target !== null) {
        if (container.current?.contains(target)) return;
        if (menuNode.current?.contains(target)) return;
      }
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, close]);

  // Pin the floating menu to its trigger and keep it inside the viewport.
  // Re-measured on scroll and resize so the menu tracks the trigger instead
  // of floating free. Flips direction when the preferred side has no room.
  useEffect(() => {
    if (open === null) {
      setMenuPos(null);
      return;
    }
    const update = () => {
      const trigger =
        open === "model" ? modelTrigger.current : effortTrigger.current;
      if (trigger === null) return;
      const rect = trigger.getBoundingClientRect();
      const MARGIN = 8;
      const GAP = 8;
      const MENU_H = 380;
      const MENU_W = 304;
      let dir = placement;
      if (dir === "up" && rect.top < MENU_H + MARGIN) dir = "down";
      else if (
        dir === "down" &&
        window.innerHeight - rect.bottom < 220 &&
        rect.top > MENU_H
      ) {
        dir = "up";
      }
      setMenuDir(dir);
      const width = Math.min(MENU_W, window.innerWidth - MARGIN * 2);
      const anchorLeft = open === "model" ? rect.left : rect.right - width;
      const left = Math.max(
        MARGIN,
        Math.min(anchorLeft, window.innerWidth - width - MARGIN),
      );
      setMenuPos(
        dir === "down"
          ? {
              top: Math.min(
                rect.bottom + GAP,
                window.innerHeight - MARGIN - 48,
              ),
              left,
              width,
            }
          : {
              bottom: Math.max(window.innerHeight - rect.top + GAP, MARGIN),
              left,
              width,
            },
      );
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [open, placement]);

  // Searching a long model list should start with the caret already there.
  useEffect(() => {
    if (open === "model" && modelOptions.length > SEARCH_THRESHOLD) {
      searchField.current?.focus();
    }
  }, [open, modelOptions.length]);

  /** Pressing the trigger of the open menu closes it; otherwise it swaps. */
  const toggle = (next: "model" | "effort") => {
    if (disabled) return;
    setOpen((current) => {
      if (current === next) {
        setSearch("");
        return null;
      }
      setSearch("");
      return next;
    });
  };

  const pickModel = (id: string) => {
    onModel(id);
    close();
  };

  const pickEffort = (id: string) => {
    onEffort(id);
    close();
  };

  // An effort the menu does not list (e.g. the provider default while the
  // composer offers the CLI ladder) reads as Default, never as the ladder's
  // first rung.
  const effortName = efforts.some((option) => option.id === effort)
    ? prettyEffortName(efforts, effort)
    : "Default";
  const modelShortName = modelDisplayName(modelLabel);
  const aria = {
    "aria-haspopup": "dialog" as const,
    "aria-expanded": open !== null,
  };

  const modelMenu =
    open === "model" && modelSelectable ? (
      <div className="modelpick__panel modelpick__panel--floating" role="dialog" aria-label={`Model · ${providerName}`}>
        <div className="modelpick__menuhead">
          <span className="modelpick__menutitle">{providerName} models</span>
          <span className="modelpick__menucount">
            {modelRows.length} {modelRows.length === 1 ? "model" : "models"}
          </span>
        </div>
        {modelOptions.length > SEARCH_THRESHOLD ? (
          <div className="modelpick__searchwrap">
            <span className="modelpick__searchicon" aria-hidden="true">
              <SearchIcon size={13} />
            </span>
            <input
              ref={searchField}
              type="text"
              className="modelpick__search"
              placeholder={`Search ${providerName} models…`}
              value={search}
              onChange={(event) => setSearch(event.currentTarget.value)}
              onKeyDown={(event) => event.stopPropagation()}
              aria-label="Search models"
            />
          </div>
        ) : null}
        <div className="modelpick__list" role="listbox" aria-label="Model">
          {defaultOption !== undefined && search.length === 0 ? (
            <button
              type="button"
              role="option"
              aria-selected={modelId === ""}
              className="modelpick__section"
              data-selected={modelId === ""}
              title="Use the provider's own default model"
              onClick={() => pickModel(defaultOption.id)}
            >
              <span className="modelpick__sectiontext">
                <span className="modelpick__sectiontitle">
                  {modelDisplayName(defaultOption.label)}
                </span>
                <span className="modelpick__sectionsub">
                  Recommended · provider default
                </span>
              </span>
              {modelId === "" ? (
                <CheckIcon size={14} className="modelpick__itemcheck" />
              ) : null}
            </button>
          ) : null}
          {visible.map((option) => (
            <button
              key={option.id}
              type="button"
              role="option"
              aria-selected={option.id === modelId}
              className="modelpick__item"
              data-selected={option.id === modelId}
              title={option.label}
              onClick={() => pickModel(option.id)}
            >
              <span className="modelpick__itemicon" aria-hidden="true">
                <AgentIcon
                  iconKey={iconKeyForModelOrProvider(providerId, option.id)}
                  size={15}
                  colored
                />
              </span>
              <span className="modelpick__itemtext">
                <span className="modelpick__itemname">
                  {modelDisplayName(option.label)}
                </span>
                {option.effortOptions !== undefined && option.effortOptions.length > 0 ? (
                  <span className="modelpick__itemmeta">
                    {option.effortOptions.length}{" "}
                    {option.effortOptions.length === 1 ? "level" : "levels"}
                  </span>
                ) : null}
              </span>
              {option.id === modelId ? (
                <CheckIcon size={14} className="modelpick__itemcheck" />
              ) : null}
            </button>
          ))}
          {visible.length === 0 && (defaultOption === undefined || search.length > 0) ? (
            <span className="modelpick__empty">No models match “{search}”</span>
          ) : null}
        </div>
      </div>
    ) : null;

  const effortMenu =
    open === "effort" && showEffort ? (
      <div
        className="modelpick__panel modelpick__panel--effort modelpick__panel--floating"
        role="dialog"
        aria-label="Reasoning effort"
      >
        <div className="modelpick__menuhead">
          <span className="modelpick__menutitle">Reasoning effort</span>
          <span className="modelpick__menucount" title={modelLabel}>
            {modelName ?? modelShortName}
          </span>
        </div>
        <div className="modelpick__list" role="listbox" aria-label="Reasoning effort">
          {efforts.map((option) => {
            const selected = option.id === effort;
            return (
              <button
                key={option.id}
                type="button"
                role="option"
                aria-selected={selected}
                className="modelpick__effortrow"
                data-selected={selected}
                title={effortHint(option.id)}
                onClick={() => pickEffort(option.id)}
              >
                <span className="modelpick__efforttext">
                  <span className="modelpick__effortrowname">
                    {prettyEffortName(efforts, option.id)}
                  </span>
                  <span className="modelpick__effortrowhint">
                    {effortHint(option.id)}
                  </span>
                </span>
                {selected ? (
                  <CheckIcon size={14} className="modelpick__itemcheck" />
                ) : null}
              </button>
            );
          })}
        </div>
      </div>
    ) : null;

  // The open menu floats in a body-level portal so no scroll container
  // between the trigger and the page can slice it off. Positioned from the
  // trigger's viewport rect, clamped inside the window, flipping sides when
  // the preferred side has no room.
  const floatingMenu =
    open !== null && menuPos !== null
      ? createPortal(
          <div
            ref={menuNode}
            className="modelpick__portal"
            data-dir={menuDir}
            style={{
              top: menuPos.top,
              bottom: menuPos.bottom,
              left: menuPos.left,
              width: menuPos.width,
            }}
          >
            {open === "model" ? modelMenu : effortMenu}
          </div>,
          document.body,
        )
      : null;

  return (
    <div
      className={className === undefined ? "modelpick" : `modelpick ${className}`}
      data-placement={placement}
      data-variant={variant}
      data-open={open !== null}
      data-panel={open ?? undefined}
      ref={container}
    >
      {variant === "rows" ? (
        <>
          <div className="modelpick__row">
            <span className="modelpick__rowlabel">Model</span>
            {modelSelectable ? (
              <button
                ref={modelTrigger}
                type="button"
                className="modelpick__select"
                disabled={disabled}
                title={modelTitle ?? `${providerName} · ${modelLabel}`}
                onClick={() => toggle("model")}
                {...aria}
              >
                <AgentIcon
                  iconKey={iconKeyForModelOrProvider(providerId, modelId)}
                  size={15}
                  colored
                />
                <span className="modelpick__selectlabel">
                  {providerName} · {modelShortName}
                </span>
                <ChevronsUpDownIcon size={13} />
              </button>
            ) : (
              <span className="modelpick__select is-static" title={modelLabel}>
                <span className="modelpick__selectlabel">{modelLabel}</span>
              </span>
            )}
          </div>
          {showEffort ? (
            <div className="modelpick__row">
              <span className="modelpick__rowlabel">Reasoning effort</span>
              <button
                ref={effortTrigger}
                type="button"
                className="modelpick__select"
                disabled={disabled}
                title={effortTitle ?? `Reasoning effort for ${modelShortName}`}
                onClick={() => toggle("effort")}
                {...aria}
              >
                <LightningIcon size={13} />
                <span className="modelpick__selectlabel">{effortName}</span>
                <ChevronsUpDownIcon size={13} />
              </button>
            </div>
          ) : null}
          {floatingMenu}
        </>
      ) : (
        <div className="modelpick__split" role="group" aria-label="Model and reasoning effort">
          {modelSelectable && showModelTrigger ? (
            <button
              ref={modelTrigger}
              type="button"
              className="modelpick__trigger"
              disabled={disabled}
              data-active={open === "model"}
              title={modelTitle ?? `${providerName} · ${modelLabel}`}
              onClick={() => toggle("model")}
              {...aria}
            >
              <AgentIcon
                iconKey={iconKeyForModelOrProvider(providerId, modelId)}
                size={14}
                colored
              />
              <span className="modelpick__triggerlabel">{modelShortName}</span>
              <span className="modelpick__triggerchev" aria-hidden="true">
                <ChevronIcon size={11} />
              </span>
            </button>
          ) : (
            <span
              className="modelpick__trigger is-static"
              title={staticTitle ?? modelLabel}
            >
              <span className="modelpick__triggerlabel">{modelShortName}</span>
            </span>
          )}
          {showEffort ? (
            <>
              <span className="modelpick__divider" aria-hidden="true" />
              <button
                ref={effortTrigger}
                type="button"
                className="modelpick__trigger modelpick__trigger--effort"
                disabled={disabled}
                data-active={open === "effort"}
                title={effortTitle ?? `Reasoning effort · ${effortName}`}
                onClick={() => toggle("effort")}
                {...aria}
              >
                <span className="modelpick__triggerchev modelpick__triggerchev--bolt" aria-hidden="true">
                  <LightningIcon size={12} />
                </span>
                <span className="modelpick__triggerlabel">{effortName}</span>
                <span className="modelpick__triggerchev" aria-hidden="true">
                  <ChevronIcon size={11} />
                </span>
              </button>
            </>
          ) : null}
        </div>
      )}
      {floatingMenu}
    </div>
  );
}
