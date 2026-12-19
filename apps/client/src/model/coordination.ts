/**
 * What a front end shows of the work around conversations: Projects (outcomes a Tag owns,
 * with a budget and a status), the operator inbox (questions and approval requests waiting on a
 * person), Teams and their Workstream posts, and the Work Sessions a conversation's turns
 * started. View types and the rules for showing them; no DOM and no Node.js.
 */

export type ProjectStatus =
  | "working"
  | "blocked"
  | "limited"
  | "ready_for_review"
  | "completed"
  | "cancelled"
  | "unspecified";

/** An amount in a currency's minor units, such as cents: `{ minor: 1250, currency: "USD" }`. */
export interface Money {
  minor: number;
  currency: string;
}

export interface Project {
  projectId: string;
  ownerTagId: string;
  /** The owner's Session the Project works in; follow-ups go there. */
  sessionId: string;
  outcome: string;
  status: ProjectStatus;
  revision: number;
  ongoing: boolean;
  /** The owner's first turn; empty while it could not start. */
  startingRunId: string;
  deadlineMs?: number;
  budget?: Money;
  /** What its work reported spending, in the budget's currency. */
  spentMinor?: number;
  pausedAtMs?: number;
  /** Working, but its owner's last turn left nothing running and asked nothing. */
  idleSinceMs?: number;
  completionSummary?: string;
  /** Who created it, such as `operator:local`; empty for one a surface thread started. */
  createdBy: string;
}

/** A new Project, as the form submits it. Its ID is chosen once, so a retry starts the same one. */
export interface NewProject {
  projectId: string;
  ownerTagId: string;
  outcome: string;
  budget?: Money;
}

export function projectOpen(project: Pick<Project, "status">): boolean {
  return project.status !== "completed" && project.status !== "cancelled";
}

/** Why an open Project is held, as the rail shows it, or nothing while it works. */
export function projectHold(project: Project): string | undefined {
  if (project.pausedAtMs !== undefined) return "paused";
  switch (project.status) {
    case "blocked":
      return "blocked";
    case "limited":
      return "limited";
    case "ready_for_review":
      return "review";
    default:
      return undefined;
  }
}

/** A Project's status in words: `working`, `ready for review`… */
export function statusLabel(status: ProjectStatus): string {
  return status === "ready_for_review" ? "ready for review" : status;
}

const SYMBOLS: Record<string, string> = {
  USD: "$",
  EUR: "€",
  GBP: "£",
  JPY: "¥",
  CAD: "CA$",
  AUD: "A$",
  INR: "₹",
  CNY: "CN¥",
  KRW: "₩",
  BRL: "R$",
  MXN: "MX$",
  NZD: "NZ$",
  HKD: "HK$",
  ILS: "₪",
  VND: "₫",
  TWD: "NT$",
};

/** ISO 4217 minor digits that are not 2. */
const MINOR_DIGITS: Record<string, number> = {
  BIF: 0,
  CLP: 0,
  DJF: 0,
  GNF: 0,
  ISK: 0,
  JPY: 0,
  KMF: 0,
  KRW: 0,
  PYG: 0,
  RWF: 0,
  UGX: 0,
  UYI: 0,
  VND: 0,
  VUV: 0,
  XAF: 0,
  XOF: 0,
  XPF: 0,
  BHD: 3,
  IQD: 3,
  JOD: 3,
  KWD: 3,
  LYD: 3,
  OMR: 3,
  TND: 3,
};

const digitsOf = (currency: string) => MINOR_DIGITS[currency] ?? 2;
const currencyCode = (code: string) => /^[A-Z]{3}$/u.test(code);

/** An amount as a person reads it: `$1,250.00`, `EUR 3.10`, `¥300`. */
export function formatMoney(minor: number, currency: string): string {
  if (!currencyCode(currency)) return `${minor} ${currency} minor units`;
  const digits = digitsOf(currency);
  const sign = minor < 0 ? "-" : "";
  const value = Math.abs(minor);
  const scale = 10 ** digits;
  const whole = Math.floor(value / scale)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/gu, ",");
  const amount =
    digits > 0 ? `${whole}.${String(value % scale).padStart(digits, "0")}` : `${whole}`;
  const symbol = SYMBOLS[currency];
  return symbol ? `${sign}${symbol}${amount}` : `${sign}${currency} ${amount}`;
}

/** `formatMoney` without zero cents: `$300`, `$12.50`. */
export function shortMoney(minor: number, currency: string): string {
  const text = formatMoney(minor, currency);
  return text.replace(/\.0+$/u, "");
}

const BUDGET =
  /^(?:\$\s*((?:[0-9]+|[0-9]{1,3}(?:,[0-9]{3})+)(?:\.[0-9]+)?)|((?:[0-9]+|[0-9]{1,3}(?:,[0-9]{3})+)(?:\.[0-9]+)?)\s*([A-Za-z]{3}))$/u;

/**
 * A budget as a person types it: an amount and its currency code (`300 USD`, `12.5 eur`) or a
 * dollar amount (`$12.50`). Empty is no budget. Throws why a text is not a budget.
 */
export function parseBudget(text: string): Money | undefined {
  const trimmed = text.trim();
  if (trimmed === "") return undefined;
  const match = BUDGET.exec(trimmed);
  if (!match) throw "A budget is an amount and its currency, such as 300 USD or $12.50.";
  let amount = match[1];
  let currency = "USD";
  if (amount === undefined) {
    amount = match[2] ?? "";
    currency = (match[3] ?? "").toUpperCase();
  }
  const [whole = "", fraction = ""] = amount.replace(/,/gu, "").split(".");
  const digits = digitsOf(currency);
  if (fraction.length > digits) {
    throw digits === 0
      ? `A ${currency} budget has no decimal places.`
      : `A ${currency} budget has at most ${digits} decimal places.`;
  }
  const minor = Number(`${whole}${fraction.padEnd(digits, "0")}`);
  if (!Number.isSafeInteger(minor)) throw "That budget is too large.";
  if (minor <= 0) throw "A budget must be more than zero.";
  return { minor, currency };
}

/** What a Project's rail row says after its outcome: its hold, or spend against its budget. */
export function projectDetail(project: Project): string {
  const hold = projectHold(project);
  if (hold) return hold;
  const budget = project.budget;
  if (budget) {
    return `${shortMoney(project.spentMinor ?? 0, budget.currency)} of ${shortMoney(budget.minor, budget.currency)}`;
  }
  if (project.spentMinor !== undefined && project.spentMinor > 0) return "spending";
  return "";
}

/** A new Project's ID: the outcome's first words and a random suffix, such as `ship-sso-3f9a01c2`. */
export function newProjectId(outcome: string, random: () => number = Math.random): string {
  const words =
    outcome
      .toLowerCase()
      .match(/[a-z0-9]+/gu)
      ?.slice(0, 3) ?? [];
  let slug = words.join("-");
  if (slug.length > 40) slug = slug.slice(0, 40).replace(/^-+|-+$/gu, "");
  const suffix = Array.from({ length: 8 }, () => Math.floor(random() * 16).toString(16)).join("");
  return `${slug || "project"}-${suffix}`;
}

/**
 * Whether `text` is the `/project` command, and its outcome: `/project Ship it` is `"Ship it"`, and
 * `/project` alone is `""` (it requests a draft). Anything else is `undefined`.
 */
export function projectOutcome(text: string): string | undefined {
  const trimmed = text.trim();
  const match = /^\/project(?:\s+([\s\S]*))?$/u.exec(trimmed);
  return match ? (match[1] ?? "").trim() : undefined;
}

/**
 * The Project a reply says `/project` created: the Gateway answers `Created Project ID: …`.
 * The reply is the home of that Project in the conversation.
 */
export function createdProjectId(reply: string): string | undefined {
  const rest = reply.startsWith("Created Project ") ? reply.slice("Created Project ".length) : "";
  const colon = rest.indexOf(":");
  if (colon <= 0) return undefined;
  const id = rest.slice(0, colon);
  return /[\s]/u.test(id) ? undefined : id;
}

/** The line under a Project's home reply once it needs a person or ended; nothing while it works. */
export function projectHomeLine(project: Project): string | undefined {
  const id = project.projectId;
  const summary = project.completionSummary?.split("\n")[0]?.trim();
  const said = (text: string) => (summary ? `${text}: ${summary}` : text);
  switch (project.status) {
    case "ready_for_review":
      return `${said(`Project ${id} is ready for your review`)} · open it under Projects to check the evidence`;
    case "completed":
      return said(`Project ${id} is complete`);
    case "cancelled":
      return `Project ${id} was cancelled.`;
    default:
      return undefined;
  }
}

export type InboxKind =
  | "question"
  | "approval"
  | "budget"
  | "limit"
  | "attention"
  | "mcp_login"
  | "team_halt"
  | "credential_expiry";

/** One item waiting on an operator: a question to answer, an approval to decide, or a held Project. */
export interface InboxItem {
  key: string;
  kind: InboxKind;
  projectId: string;
  runId: string;
  attemptId?: string;
  /** Why it waits, as the Gateway says. */
  reason: string;
  actionableSinceMs: number;
  question?: { text: string; askedAtMs: number; truncated: boolean };
  approval?: { approvalId: string; tagId: string; summary: string };
  /** For an uncertain Attempt: what it blocks and what its Worker Host confirmed. */
  uncertain?: UncertainAttempt;
}

/** An uncertain Attempt waiting for a decision; its Session runs no later turn until then. */
export interface UncertainAttempt {
  tagId: string;
  sessionId: string;
  /** The Session's queued turns that wait for the decision. */
  blockedRuns: number;
  /** What the execution report says of cleanup: `confirmed` once the host saw it stop. */
  cleanup: string;
  /** The execution report classifies every limited dimension of the Attempt. */
  complete: boolean;
  /** When SuperTag settles it on its own, running it again when it can; absent when a person must decide. */
  autoResolveAtMs?: number;
  /** Why a person must decide, such as a message it already sent. */
  heldReason?: string;
}

/**
 * The audited evidence an app records with its decision about an uncertain turn: where and by
 * whom it was made, and what the execution report said.
 */
export function resolutionEvidence(
  app: string,
  principal: string,
  report: { cleanup: string; complete: boolean },
): string {
  return `Resolved from the ${app} by ${principal}: cleanup ${report.cleanup}, complete ${report.complete} per execution report.`;
}

/** The mark before an inbox item: `?` a question, `!` an approval request, `·` anything else. */
export function inboxMark(item: Pick<InboxItem, "kind">): string {
  return item.kind === "question" ? "?" : item.kind === "approval" ? "!" : "·";
}

/** An inbox item in one line. */
export function inboxLine(item: InboxItem): string {
  if (item.question) return item.question.text;
  if (item.approval) return item.approval.summary;
  return item.reason || item.kind.replace("_", " ");
}

/** An approval request in full, as `supertag get approval` shows it. */
export interface ApprovalDetails {
  approvalId: string;
  action: string;
  resource: string;
  summary: string;
  /** The arguments it would run with, as indented JSON. */
  arguments: string;
  pending: boolean;
  state: string;
}

export interface Team {
  teamId: string;
  name: string;
  memberTagIds: string[];
  revision: number;
}

export interface WorkstreamPost {
  postId: string;
  teamId: string;
  authorTagId: string;
  toTagIds: string[];
  body: string;
  sequence: number;
  createdAtMs: number;
}

/** What a Work Session delivered: the commits and how many files changed. */
export interface WorkDelivery {
  workspaceId: string;
  baseCommit: string;
  headCommit: string;
  committed: boolean;
  changedFiles: number;
}

/** Longer work a turn started, as its own Session of a Tag. */
export interface WorkSession {
  workSessionId: string;
  title: string;
  tagId: string;
  parentTagId: string;
  parentSessionId: string;
  starterRunId: string;
  latestRunId: string;
  latestRunState: string;
  /** A running Run, even when a follow-up is already queued. */
  runningRunId?: string;
  reportRunId?: string;
  reportRunState?: string;
  projectId?: string;
  delivery?: WorkDelivery;
  /** The question it waits on. */
  question?: string;
  /** Pending requests this operator can decide, matched by Run. */
  approvals?: { approvalId: string; summary: string }[];
  closedAtMs?: number;
  closeReason?: string;
  /** Recent interventions, newest first, when reading this Work Session in detail. */
  interventions?: { actor: string; action: string; runId: string; atMs: number }[];
}

/** A conversation or Project parent can relay a message once the turn finishes. */
export function canContinueWorkSession(work: WorkSession): boolean {
  return (
    (work.closedAtMs === undefined || work.closeReason === "idle") &&
    work.tagId === work.parentTagId &&
    !work.runningRunId &&
    !work.approvals?.length &&
    (work.latestRunState === "succeeded" || work.latestRunState === "failed") &&
    (!!work.projectId || work.parentSessionId.startsWith("conversation/"))
  );
}

export interface GuidanceReceipt {
  state: string;
  followerRunId?: string | undefined;
  followerState?: string;
}

/** An offer is not a delivery confirmation. A rejected live offer keeps its queued Run. */
export function guidanceReceipt({ state, followerRunId, followerState }: GuidanceReceipt): string {
  switch (state) {
    case "accepted":
      return "The running Run accepted your guidance.";
    case "pending":
    case "dispatching":
      return "Guidance offered to the running Run. Delivery is pending.";
    case "rejected":
    case "withdrawn":
    case "retried":
      if (!followerRunId) return "The running Run did not accept your guidance.";
      if (followerState && followerState !== "queued")
        return `Guidance assigned to follow-up Run ${followerRunId} · ${followerState}.`;
      return `Guidance queued for follow-up Run ${followerRunId}.`;
    case "failed":
      return "Guidance delivery failed.";
    default:
      return "Guidance delivery is uncertain. Check the Run before sending again.";
  }
}

export function workOrigin(work: WorkSession): string {
  if (work.projectId) return `Project ${work.projectId}`;
  if (work.parentSessionId === `inbox:${work.parentTagId}`) return "Tag inbox";
  return `Session ${work.parentSessionId}`;
}

/** A Work Session's state in a few words: `working`, `waiting on you`, `closed: idle`… */
export function workState(work: WorkSession): string {
  if (work.closedAtMs !== undefined)
    return work.closeReason ? `closed: ${work.closeReason}` : "closed";
  if (work.approvals?.length) return "waiting for approval";
  if (work.question) return "waiting for an answer";
  if (work.runningRunId)
    return work.runningRunId === work.latestRunId ? "working" : "working · follow-up queued";
  if (work.latestRunState === "queued") return "queued";
  if (work.latestRunState === "claimed") return "starting";
  if (["failed", "cancelled", "uncertain"].includes(work.latestRunState))
    return work.latestRunState;
  const report = work.reportRunState;
  if (report === "succeeded") return "reported";
  const state = work.latestRunState;
  if (state === "running") return "working";
  if (state === "unspecified" || !state) return "unknown";
  return state;
}

/** Where a Work Session's changes are and how to review them: its branch and pull request. */
export interface WorkBranch {
  branch: string;
  /** The commit to diff against, and the branch that was its base. */
  baseCommit: string;
  baseRef?: string;
  headCommit: string;
  pullRequest?: string;
}

/** A Work Session's diff, or why there is none, with a note when it differs from what was recorded. */
export interface WorkDiff {
  text?: string;
  reason?: string;
  note?: string;
}
