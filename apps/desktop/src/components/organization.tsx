import type { Gateway, OrganizationEvent, Tag, TagSummary } from "@supertag/client/model";
import { Activity, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";

type Snapshot = { rows: OrganizationEvent[]; error?: boolean; loaded?: boolean };
const active = (row: OrganizationEvent) => ["running", "queued", "claimed"].includes(row.state);
const label = (state: string) => state.replaceAll("_", " ");

export function withActivity(rows: OrganizationEvent[], conversations: Record<string, TagSummary>) {
  const updated = { ...conversations };
  const seen = new Set<string>();
  for (const row of [...rows.filter(active), ...rows.filter((r) => !active(r))]) {
    if (seen.has(row.tagId)) continue;
    seen.add(row.tagId);
    const direct = conversations[row.tagId];
    if (
      direct?.asking ||
      direct?.unread ||
      direct?.working ||
      (direct?.preview && (direct.lastActivityMs ?? 0) >= row.at && !active(row))
    )
      continue;
    updated[row.tagId] = {
      ...direct,
      preview: `${row.kind} · ${label(row.state)}`,
      working: active(row),
      lastActivityMs: row.at || direct?.lastActivityMs,
    };
  }
  return updated;
}

export function useOrganization(gateway: Gateway): Snapshot {
  const [snapshot, setSnapshot] = useState<Snapshot & { gateway?: Gateway }>({ rows: [] });
  useEffect(() => {
    if (!gateway.organizationActivity) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      try {
        const rows = await gateway.organizationActivity?.();
        if (!stopped && rows) setSnapshot({ gateway, rows, loaded: true });
      } catch {
        if (!stopped) setSnapshot({ gateway, rows: [], error: true });
      }
      if (!stopped) timer = setTimeout(load, 15000);
    };
    void load();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [gateway]);
  return snapshot.gateway === gateway ? snapshot : { rows: [] };
}

export function ActivityFeed({ events, tags }: { events: Snapshot; tags: Tag[] }) {
  const modal = useRef<HTMLDialogElement>(null);
  const [filter, select] = useState("");
  const rows = events.rows.filter((row) => !filter || row.tagId === filter);
  const count = events.rows.filter(active).length;
  return (
    <>
      <button className="org-open" type="button" onClick={() => modal.current?.showModal()}>
        <Activity size={16} /> Team activity {count > 0 && <strong>{count} active</strong>}
      </button>
      <dialog ref={modal} className="org-feed" aria-labelledby="org-title">
        <header>
          <h2 id="org-title">Team activity</h2>
          <select
            aria-label="Filter by Tag"
            value={filter}
            onChange={(e) => select(e.target.value)}
          >
            <option value="">All Tags</option>
            {tags.map((t) => (
              <option key={t.tagId} value={t.tagId}>
                {t.name || t.tagId}
              </option>
            ))}
          </select>
          <button type="button" aria-label="Close activity" onClick={() => modal.current?.close()}>
            <X size={18} />
          </button>
        </header>
        {events.error ? (
          <p>Activity unavailable. Retrying automatically.</p>
        ) : !events.loaded ? (
          <p>Loading activity…</p>
        ) : !rows.length ? (
          <p>No recent team activity.</p>
        ) : null}
        {["Projects", "Recent activity"].map((title, index) => {
          const section = rows.filter((row) => (row.kind === "Project") === (index === 0));
          if (!section.length) return null;
          return (
            <section key={title}>
              <h3>{title}</h3>
              {section.map((row) => (
                <article key={row.id} data-active={active(row)}>
                  <div>
                    <b>{tags.find((tag) => tag.tagId === row.tagId)?.name || row.tagId}</b> ·{" "}
                    {row.kind}
                    {row.detail && <small>{row.detail}</small>}
                  </div>
                  <div>
                    {label(row.state)}
                    {row.at > 0 && <small>{new Date(row.at).toLocaleString()}</small>}
                  </div>
                </article>
              ))}
            </section>
          );
        })}
      </dialog>
    </>
  );
}
