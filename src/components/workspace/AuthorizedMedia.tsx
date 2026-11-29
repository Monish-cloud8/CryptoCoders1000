import { useEffect, useState } from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { isTauriDesktop } from "../../workspace/updater";

export function AuthorizedMedia({ source, kind = "image", name, className }: {
  source: string; kind?: "image" | "video"; name: string; className?: string;
}) {
  const remote = /^(?:https?:|data:|blob:)/i.test(source) || !isTauriDesktop();
  const [approved, setApproved] = useState<{ source: string; url: string } | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (remote) return;
    let active = true;
    invoke<string>("authorize_media_source", { source }).then(path => {
      if (active) setApproved({ source, url: convertFileSrc(path) });
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [source, remote]);
  const url = remote ? source : approved?.source === source ? approved.url : undefined;
  if (!url) return <span className={className}>{failed ? "Preview unavailable" : "Loading preview…"}</span>;
  return kind === "image"
    ? <img className={className} src={url} alt={name} loading="lazy" />
    : <video className={className} src={url} controls playsInline preload="metadata" />;
}
