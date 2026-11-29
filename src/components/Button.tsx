import type { ButtonHTMLAttributes, ReactNode } from "react";

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  icon?: ReactNode;
  variant?: "primary" | "secondary" | "ghost" | "danger";
  /** Smaller control height, for toolbars and dense rows. */
  compact?: boolean;
  /**
   * Waiting on something real. The button keeps its label and reports the wait
   * to a screen reader, rather than swapping to a spinner nobody can name.
   */
  loading?: boolean;
};

export function Button({
  icon,
  children,
  className,
  variant = "primary",
  compact = false,
  loading = false,
  disabled,
  type = "button",
  ...rest
}: ButtonProps) {
  return (
    <button
      type={type}
      className={[
        `btn btn--${variant}`,
        compact ? "btn--compact" : null,
        className,
      ]
        .filter(Boolean)
        .join(" ")}
      data-loading={loading ? "true" : undefined}
      aria-busy={loading || undefined}
      disabled={disabled === true || loading}
      {...rest}
    >
      {icon && !loading ? <span className="btn__icon">{icon}</span> : null}
      {children}
    </button>
  );
}
