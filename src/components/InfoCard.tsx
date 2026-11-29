import type { ReactNode } from "react";

type InfoCardProps = {
  title: string;
  /** Short value shown next to the title, e.g. a tier or a percentage. */
  headline?: ReactNode;
  children: ReactNode;
};

export function InfoCard({ title, headline, children }: InfoCardProps) {
  return (
    <section className="card">
      <header className="card__header">
        <h3 className="card__title">{title}</h3>
        {headline ? <div className="card__headline">{headline}</div> : null}
      </header>
      <div className="card__body">{children}</div>
    </section>
  );
}
