import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { createPortal } from "react-dom";
import { AgentIcon } from "../AgentIcon";
import { CheckIcon, ChevronIcon, SearchIcon } from "../Icons";
import {
  useSquadModelOptions,
  type SquadModelOption,
} from "../../workspace/useSquadModelOptions";

type SquadModelPickerProps = {
  runtimeId: string;
  displayName: string;
  iconKey: string;
  scope: string;
  id: string;
  modelId: string | null;
  mixed?: boolean;
  onChange: (modelId: string | null) => void;
};

type MenuPosition = {
  left: number;
  top?: number;
  bottom?: number;
  width: number;
  maxHeight: number;
  direction: "up" | "down";
};

const VIEWPORT_GUTTER = 12;
const MENU_GAP = 8;

export function SquadModelPicker({
  runtimeId,
  displayName,
  iconKey,
  scope,
  id,
  modelId,
  mixed = false,
  onChange,
}: SquadModelPickerProps) {
  const { options, status } = useSquadModelOptions(runtimeId);
  const isOpenCode = runtimeId === "opencode";
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [menuPosition, setMenuPosition] = useState<MenuPosition | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const portalRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const selectedOption = options.find((option) => option.id === modelId);
  const selectedOptionMissing = modelId !== null && selectedOption === undefined;
  const query = search.trim().toLowerCase();
  const showSelectedUnavailable =
    selectedOptionMissing &&
    (modelId !== null && (!isOpenCode || query === "" || modelId.toLowerCase().includes(query)));
  const menuReady = menuPosition !== null;
  const filteredOptions = useMemo(() => {
    if (!isOpenCode || query === "") return options;
    return options.filter((option) =>
      `${option.name ?? ""} ${option.label} ${option.provider ?? ""} ${option.id}`
        .toLowerCase()
        .includes(query),
    );
  }, [isOpenCode, options, query]);

  const groupedOptions = useMemo(() => {
    if (!isOpenCode) return [];
    const providers = new Map<string, SquadModelOption[]>();
    for (const option of filteredOptions) {
      const provider = option.provider || option.id.split("/")[0] || "Other";
      const group = providers.get(provider) ?? [];
      group.push(option);
      providers.set(provider, group);
    }
    return [...providers.entries()]
      .sort(([left], [right]) => left.localeCompare(right, undefined, { sensitivity: "base" }))
      .map(([provider, models]) => ({
        provider,
        models: [...models].sort((left, right) =>
          (left.name ?? left.label).localeCompare(right.name ?? right.label, undefined, {
            sensitivity: "base",
          }),
        ),
      }));
  }, [filteredOptions, isOpenCode]);

  const visibleCount = isOpenCode ? filteredOptions.length : options.length;
  const currentName = mixed
    ? "Different models selected"
    : modelId === null
      ? "Provider default"
      : selectedOption?.name ?? selectedOption?.label ?? "Unavailable model";
  const currentDetail = mixed
    ? "Choose one model for the full roster"
    : modelId === null
      ? `Uses ${displayName}'s configured model`
      : selectedOption?.id ?? modelId;

  const openMenu = (focusLast = false) => {
    setSearch("");
    setOpen(true);
    if (!isOpenCode) {
      window.requestAnimationFrame(() => {
        const items = listRef.current?.querySelectorAll<HTMLButtonElement>(
          '[role="option"]:not(:disabled)',
        );
        if (items?.length) items[focusLast ? items.length - 1 : 0]?.focus();
      });
    }
  };

  const closeMenu = (restoreFocus = false) => {
    setOpen(false);
    setSearch("");
    if (restoreFocus) {
      window.requestAnimationFrame(() => triggerRef.current?.focus());
    }
  };

  const chooseModel = (nextModelId: string | null) => {
    onChange(nextModelId);
    closeMenu(true);
  };

  useLayoutEffect(() => {
    if (!open) {
      setMenuPosition(null);
      return;
    }

    const updatePosition = () => {
      const trigger = triggerRef.current;
      if (trigger === null) return;
      const rect = trigger.getBoundingClientRect();
      const width = Math.min(
        Math.max(rect.width, 340),
        480,
        window.innerWidth - VIEWPORT_GUTTER * 2,
      );
      const left = Math.max(
        VIEWPORT_GUTTER,
        Math.min(rect.left, window.innerWidth - width - VIEWPORT_GUTTER),
      );
      const spaceBelow = Math.max(
        0,
        window.innerHeight - rect.bottom - MENU_GAP - VIEWPORT_GUTTER,
      );
      const spaceAbove = Math.max(
        0,
        rect.top - MENU_GAP - VIEWPORT_GUTTER,
      );
      const direction = spaceBelow < 300 && spaceAbove > spaceBelow ? "up" : "down";
      const availableSpace = direction === "down" ? spaceBelow : spaceAbove;
      const maxHeight = Math.max(150, Math.min(420, availableSpace));
      setMenuPosition(
        direction === "down"
          ? {
              left,
              top: Math.min(rect.bottom + MENU_GAP, window.innerHeight - maxHeight - VIEWPORT_GUTTER),
              width,
              maxHeight,
              direction,
            }
          : {
              left,
              bottom: Math.max(window.innerHeight - rect.top + MENU_GAP, VIEWPORT_GUTTER),
              width,
              maxHeight,
              direction,
            },
      );
    };

    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open || !isOpenCode || !menuReady) return;
    const frame = window.requestAnimationFrame(() => searchRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, [isOpenCode, menuReady, open]);

  useEffect(() => {
    if (!open) return;
    const dismissOutside = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (triggerRef.current?.contains(target) || portalRef.current?.contains(target)) return;
      closeMenu();
    };
    document.addEventListener("pointerdown", dismissOutside);
    return () => document.removeEventListener("pointerdown", dismissOutside);
  }, [open]);

  const focusOption = (target: EventTarget | null, direction: 1 | -1) => {
    const items = [...(listRef.current?.querySelectorAll<HTMLButtonElement>(
      '[role="option"]:not(:disabled)',
    ) ?? [])];
    if (items.length === 0) return;
    const index = items.findIndex((item) => item === target);
    const nextIndex = index < 0
      ? direction > 0 ? 0 : items.length - 1
      : (index + direction + items.length) % items.length;
    items[nextIndex]?.focus();
  };

  const onMenuKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeMenu(true);
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (event.target instanceof HTMLInputElement) {
      event.preventDefault();
      focusOption(null, event.key === "ArrowDown" ? 1 : -1);
    } else if (event.target instanceof HTMLButtonElement) {
      event.preventDefault();
      focusOption(event.target, event.key === "ArrowDown" ? 1 : -1);
    }
  };

  const onTriggerKeyDown = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (open && event.key === "Escape") {
      event.preventDefault();
      closeMenu(true);
      return;
    }
    if (!open && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      openMenu(event.key === "ArrowUp");
    }
  };

  const onFocusLeave = (nextTarget: EventTarget | null) => {
    if (
      nextTarget instanceof Node &&
      (triggerRef.current?.contains(nextTarget) || portalRef.current?.contains(nextTarget))
    ) {
      return;
    }
    // On macOS, pointering a button can blur the search input to <body> before
    // the button's click fires. Defer dismissal so the click can commit first.
    window.requestAnimationFrame(() => {
      const active = document.activeElement;
      if (
        active instanceof Node &&
        (triggerRef.current?.contains(active) || portalRef.current?.contains(active))
      ) {
        return;
      }
      closeMenu();
    });
  };

  const menuStyle: CSSProperties | undefined = menuPosition === null
    ? undefined
    : {
        left: menuPosition.left,
        top: menuPosition.top,
        bottom: menuPosition.bottom,
        width: menuPosition.width,
      };

  return (
    <div className="sqmodel-picker">
      <label className="sqmodel-picker__label" htmlFor={id}>
        <span className="sqmodel-picker__provider">{displayName}</span>
        <span className="sqmodel-picker__scope">{scope}</span>
      </label>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        className="sqmodel-picker__trigger"
        aria-label={`${displayName} model for ${scope}: ${currentName}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? `${id}-menu` : undefined}
        onClick={() => (open ? closeMenu() : openMenu())}
        onKeyDown={onTriggerKeyDown}
        onBlur={(event) => {
          if (open) onFocusLeave(event.relatedTarget);
        }}
      >
        <span className="sqmodel-picker__mark" aria-hidden="true">
          <AgentIcon iconKey={iconKey} size={17} colored />
        </span>
        <span className="sqmodel-picker__value">
          <span className="sqmodel-picker__value-name" title={currentName}>
            {currentName}
          </span>
          <span className="sqmodel-picker__value-detail" title={currentDetail}>
            {currentDetail}
          </span>
        </span>
        <span className="sqmodel-picker__trailing">
          {mixed ? (
            <span className="sqmodel-picker__badge">Mixed</span>
          ) : modelId === null ? (
            <span className="sqmodel-picker__badge">Default</span>
          ) : selectedOptionMissing ? (
            <span className="sqmodel-picker__badge sqmodel-picker__badge--warning">Unavailable</span>
          ) : null}
          <ChevronIcon size={15} open={open} />
        </span>
      </button>

      {open && menuPosition !== null
        ? createPortal(
            <div
              ref={portalRef}
              className="modelpick__portal sqmodel-picker__portal"
              data-dir={menuPosition.direction}
              style={menuStyle}
              onKeyDown={onMenuKeyDown}
              onBlurCapture={(event) => onFocusLeave(event.relatedTarget)}
            >
              <div
                id={`${id}-menu`}
                className="modelpick__panel sqmodel-picker__panel"
                role="dialog"
                aria-label={`Choose a ${displayName} model`}
                style={{ maxHeight: menuPosition.maxHeight }}
              >
                {isOpenCode ? (
                  <div className="modelpick__searchwrap sqmodel-picker__searchwrap">
                    <span className="modelpick__searchicon" aria-hidden="true">
                      <SearchIcon size={14} />
                    </span>
                    <input
                      ref={searchRef}
                      className="modelpick__search"
                      type="search"
                      value={search}
                      placeholder="Search models or providers"
                      aria-label="Search OpenCode models"
                      onChange={(event) => setSearch(event.currentTarget.value)}
                    />
                  </div>
                ) : null}

                <div className="modelpick__menuhead sqmodel-picker__menuhead">
                  <span className="modelpick__menutitle">{displayName} models</span>
                  <span className="modelpick__menucount">
                    {isOpenCode && query !== ""
                      ? `${visibleCount} of ${options.length} models`
                      : `${options.length} ${options.length === 1 ? "model" : "models"}`}
                  </span>
                </div>

                <div
                  ref={listRef}
                  className="modelpick__list sqmodel-picker__list"
                  role="listbox"
                  aria-label={`${displayName} models`}
                >
                  <button
                    type="button"
                    role="option"
                    aria-selected={!mixed && modelId === null}
                    className="modelpick__section sqmodel-picker__default"
                    data-selected={!mixed && modelId === null}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => chooseModel(null)}
                  >
                    <span className="modelpick__sectiontext">
                      <span className="modelpick__sectiontitle">Provider default</span>
                      <span className="modelpick__sectionsub">
                        Use {displayName}'s configured model
                      </span>
                    </span>
                    {!mixed && modelId === null ? (
                      <CheckIcon size={14} className="modelpick__itemcheck" />
                    ) : null}
                  </button>

                  {showSelectedUnavailable ? (
                    <button
                      type="button"
                      role="option"
                      aria-selected
                      className="modelpick__item sqmodel-picker__unavailable"
                      title={modelId ?? undefined}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => chooseModel(modelId)}
                    >
                      <span className="sqmodel-picker__option-copy">
                        <span className="sqmodel-picker__option-name">Unavailable model</span>
                        <span className="sqmodel-picker__option-id">{modelId}</span>
                      </span>
                      <CheckIcon size={14} className="modelpick__itemcheck" />
                    </button>
                  ) : null}

                  {isOpenCode
                    ? groupedOptions.map((group) => (
                        <div
                          key={group.provider}
                          className="sqmodel-picker__group"
                          role="group"
                          aria-label={`${group.provider} models`}
                        >
                          <div className="sqmodel-picker__group-heading" role="presentation">
                            <span>{group.provider}</span>
                            <span>{group.models.length}</span>
                          </div>
                          {group.models.map((option) => (
                            <button
                              key={option.id}
                              type="button"
                              role="option"
                              aria-selected={option.id === modelId}
                              className="modelpick__item sqmodel-picker__option"
                              data-selected={option.id === modelId}
                              title={option.id}
                              onMouseDown={(event) => event.preventDefault()}
                              onClick={() => chooseModel(option.id)}
                            >
                              <span className="sqmodel-picker__option-copy">
                                <span className="sqmodel-picker__option-name">
                                  {option.name ?? option.label}
                                </span>
                                <span className="sqmodel-picker__option-id">{option.id}</span>
                              </span>
                              {option.id === modelId ? (
                                <CheckIcon size={14} className="modelpick__itemcheck" />
                              ) : null}
                            </button>
                          ))}
                        </div>
                      ))
                    : filteredOptions.map((option) => (
                        <button
                          key={option.id}
                          type="button"
                          role="option"
                          aria-selected={option.id === modelId}
                          className="modelpick__item sqmodel-picker__option"
                          data-selected={option.id === modelId}
                          title={option.id}
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => chooseModel(option.id)}
                        >
                          <span className="sqmodel-picker__option-copy">
                            <span className="sqmodel-picker__option-name">
                              {option.name ?? option.label}
                            </span>
                            <span className="sqmodel-picker__option-id">{option.id}</span>
                          </span>
                          {option.id === modelId ? (
                            <CheckIcon size={14} className="modelpick__itemcheck" />
                          ) : null}
                        </button>
                      ))}

                  {visibleCount === 0 ? (
                    <div className="modelpick__empty sqmodel-picker__empty" role="presentation">
                      {isOpenCode && query !== ""
                        ? `No models match “${search.trim()}”. Try a model name, provider, or ID.`
                        : status === "loading"
                          ? `Loading ${displayName} models…`
                          : status === "unavailable"
                            ? `Could not refresh ${displayName}'s models. You can still use the provider default.`
                            : `No models are available from ${displayName}.`}
                    </div>
                  ) : null}
                </div>
              </div>
            </div>,
            document.body,
          )
        : null}

      {status === "loading" ? (
        <span className="sqmodel-picker__hint">Loading {displayName} models…</span>
      ) : status === "unavailable" ? (
        <span className="sqmodel-picker__hint">
          Could not refresh the model list. The provider default remains available.
        </span>
      ) : status === "ready" && options.length === 0 ? (
        <span className="sqmodel-picker__hint">
          No model choices were reported. The provider default remains available.
        </span>
      ) : null}
    </div>
  );
}
