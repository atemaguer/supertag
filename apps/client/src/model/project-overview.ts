import type { Project } from "./coordination";

/** A visible part of the Project and, when available, the Run behind it. */
export interface ProjectLine {
  text: string;
  runId?: string;
}

export interface ProjectOverview {
  project: Project;
  canApprove: boolean;
  sections: { heading: string; lines: ProjectLine[] }[];
}
