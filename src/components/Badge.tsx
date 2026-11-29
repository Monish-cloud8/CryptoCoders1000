import type { ReactNode } from "react";

type BadgeProps = {
  children: ReactNode;
  icon?: ReactNode;
  tone?: "neutral" | "accent" | "warning";
};

export function Badge({ children, icon, tone = "neutral" }: BadgeProps) {
  return (
    <span className={`badge badge--${tone}`}>
      {icon ? <span className="badge__icon">{icon}</span> : null}
      {children}
    </span>
  );
}
