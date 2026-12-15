import {
  describe,
  type Gateway,
  type Project,
  statusLabel,
  type WatchUpdate,
} from "@supertag/client/model";
import { useProjectOverview, useWatchRefresh, type WatchFeed } from "@supertag/client/react";
import { ChevronRight } from "lucide-react";
import { useCallback, useState } from "react";
import type { ViewActivity } from "./work-sessions";

type Scope = { gateway: Gateway; watch?: WatchFeed; onActivity?: ViewActivity };

const projectChanged = (update: WatchUpdate) => update.kind === "project";

export function TagProjects({ tagId, ...scope }: Scope & { tagId: string }) {
  const { gateway, watch } = scope;
  const [projects, setProjects] = useState<Project[]>();
  const [error, setError] = useState("");
  const read = useCallback(
    async (signal: AbortSignal) => {
      if (!gateway.projects) return;
      try {
        const rows = await gateway.projects();
        if (signal.aborted) return;
        setProjects(rows.filter((row) => row.ownerTagId === tagId));
        setError("");
      } catch (error) {
        if (!signal.aborted) setError(describe(error));
        return false;
      }
    },
    [gateway, tagId],
  );
  useWatchRefresh(read, 10000, watch, projectChanged);
  if (error || !projects?.length)
    return (
      <p className="activity-status" role="status">
        {error || (projects ? "No Projects." : "Loading Projects…")}
      </p>
    );
  return (
    <div className="work-list">
      {projects.map((project) => (
        <ProjectRow
          {...scope}
          key={project.projectId}
          projectId={project.projectId}
          listed={project}
        />
      ))}
    </div>
  );
}

export function ProjectRow({ listed, ...props }: Scope & { projectId: string; listed?: Project }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="work-item">
      <button
        className="work-toggle"
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <ChevronRight aria-hidden size={14} />
        <span>{listed?.outcome ?? `View Project ${props.projectId}`}</span>
        {listed && <small>{statusLabel(listed.status)}</small>}
      </button>
      {open && <ProjectDetail {...props} />}
    </div>
  );
}

function ProjectDetail({ gateway, watch, projectId, onActivity }: Scope & { projectId: string }) {
  const { view, error } = useProjectOverview(gateway, watch, projectId);
  if (error || !view)
    return (
      <p className="activity-status" role="status">
        {error || "Loading Project…"}
      </p>
    );
  return (
    <div className="work-detail">
      <p>{view.project.outcome}</p>
      {projectId} · {statusLabel(view.project.status)} · {view.project.ownerTagId}
      {view.sections.map(({ heading, lines }) => (
        <section key={heading}>
          <strong>{heading}</strong>
          {lines.map(({ text, runId }) => (
            <div key={JSON.stringify([text, runId])}>
              <p>{text}</p>
              {runId && (
                <div className="work-links">
                  {onActivity ? (
                    <button type="button" onClick={(e) => onActivity(runId, e.currentTarget)}>
                      View Run {runId}
                    </button>
                  ) : (
                    runId
                  )}
                </div>
              )}
            </div>
          ))}
        </section>
      ))}
    </div>
  );
}
