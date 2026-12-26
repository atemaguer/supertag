import type { Gateway, Tag, WatchUpdate } from "@supertag/client/model";
import {
  describe,
  harnessLabel,
  orderTags,
  rowSummary,
  type TagAdmin,
  type TagSummary,
} from "@supertag/client/model";
import {
  cachedMessageTexts,
  cachedRoster,
  cacheRoster,
  storedRoster,
  useConversationList,
  useConversationPrefetch,
  useCoordination,
  useGatewayWatch,
  useWatchRefresh,
  type WatchFeed,
} from "@supertag/client/react";
import { Plus } from "lucide-react";
import {
  type CSSProperties,
  type MouseEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import mascot from "../../../../assets/images/supertag-mascot-round.png";
import { nativeGateway } from "../gateway";
import { nativeNotifier, silentNotifier, useDesktopNotifications } from "../lib/notifications";
import { CommandPalette, commandKeyLabel, type PaletteAction } from "./command-palette";
import { ConversationPane, type Draft } from "./conversation";
import { type PendingApproval, tagApprovals } from "./needs-you";
import { NewTagDialog } from "./new-tag";
import { ActivityFeed, useOrganization, withActivity } from "./organization";
import { Sidebar, type SidebarMode, useSidebarShortcut, useSidebarWidth } from "./sidebar";
import { TagAvatar } from "./tag-avatar";
import { Button } from "./ui/button";

const rosterInterval = 15_000;

export type SettingsAction = (event: MouseEvent<HTMLButtonElement>) => void;
interface ShellProps {
  activity?: ReactNode;
  tags: Tag[];
  tag?: Tag;
  connected: boolean;
  switching?: boolean;
  /** What the sidebar shows about each Tag beyond its name, by Tag ID. */
  summaries?: Record<string, TagSummary>;
  /** The Gateway button, round in the rail and wide in the expanded sidebar. */
  selector(mode: SidebarMode): ReactNode;
  sidebarFooter?(mode: SidebarMode): ReactNode;
  error?: string;
  onSelectTag?(tagId: string): void;
  /** Opens the New Tag dialog, when this connection may create Tags. */
  onNewTag?(): void;
  /** Why this connection cannot create Tags. */
  newTagRefusal?: string;
  /** The Gateway and connection settings the command palette offers. */
  actions?: readonly PaletteAction[];
  /** The text of each cached message of a Tag's conversation, newest first, for search. */
  messageTexts?(tagId: string): readonly string[];
  /** Shows the Tag details panel, or hides it, from the Tag's name at the top; `open` sets it. */
  onTagDetails?(): void;
  detailsOpen?: boolean;
  /** A split conversation places the title strip inside its transcript column. */
  children?: ReactNode | ((header: ReactNode) => ReactNode);
}

const noSummaries: Record<string, TagSummary> = {};
const noActions: readonly PaletteAction[] = [];

/**
 * The window: the sidebar of Tags on the left, expanded or as a rail, and the conversation with
 * the selected Tag under a header band that names the Tag and its harness in a pill. A
 * person has one conversation with each Tag here, so selecting a Tag opens it.
 */
export function WorkspaceShell({
  activity,
  tags,
  tag,
  connected,
  switching,
  summaries,
  selector,
  sidebarFooter,
  error,
  onSelectTag,
  onNewTag,
  newTagRefusal,
  actions = noActions,
  messageTexts,
  onTagDetails,
  detailsOpen,
  children,
}: ShellProps) {
  useSidebarShortcut();
  const { mode, width, resizing, separator } = useSidebarWidth();
  const provider = tag && harnessLabel(tag.harnessKind);
  const [searching, setSearching] = useState(false);
  const shownSummaries = summaries ?? noSummaries;
  const { lead, others } = orderTags(tags, shownSummaries);
  const ordered = [...(lead ? [lead] : []), ...others];
  const paletteActions = useMemo<PaletteAction[]>(
    () => [
      ...(onNewTag || newTagRefusal
        ? [
            {
              id: "new-tag",
              label: "New Tag",
              caption: newTagRefusal ?? "a name, a harness and a Workspace",
              icon: <Plus aria-hidden />,
              shortcut: commandKeyLabel("N"),
              keywords: "create",
              disabled: !onNewTag,
              run: () => onNewTag?.(),
            },
          ]
        : []),
      ...actions,
    ],
    [onNewTag, newTagRefusal, actions],
  );
  // Who the conversation is with: the Tag's avatar and name, and the harness it runs on.
  const identity = tag && (
    <>
      <TagAvatar tag={tag} size="sm" />
      <span className="tag-name">{tag.name ?? tag.tagId}</span>
      {provider && <span className="harness">{provider}</span>}
    </>
  );
  const header = (
    <header className="topstrip drag-region">
      {tag &&
        (onTagDetails ? (
          <button
            type="button"
            className="identity-pill"
            aria-expanded={Boolean(detailsOpen)}
            aria-controls="tag-details"
            title={detailsOpen ? "Hide Tag details" : "Show Tag details"}
            onClick={() => onTagDetails()}
          >
            {identity}
          </button>
        ) : (
          <div className="identity-pill">{identity}</div>
        ))}
    </header>
  );
  return (
    <div
      className="shell"
      data-sidebar={mode}
      data-resizing={resizing || undefined}
      style={{ "--sidebar-current": `${width}px` } as CSSProperties}
    >
      <Sidebar
        activity={activity}
        mode={mode}
        tags={tags}
        tag={tag}
        connected={connected}
        summaries={summaries}
        selector={selector(mode)}
        footer={sidebarFooter?.(mode)}
        onSelectTag={onSelectTag}
        onNewTag={onNewTag}
        newTagRefusal={newTagRefusal}
        onSearch={() => setSearching((open) => !open)}
      />
      {separator}
      <main className="main" aria-label="Conversation" aria-busy={switching}>
        {typeof children !== "function" && header}
        {error && (
          <div className="sync-error" role="status">
            {error}
          </div>
        )}
        <div className="workspace-body" inert={switching}>
          {typeof children === "function" ? children(header) : children}
        </div>
      </main>
      <CommandPalette
        open={searching}
        onOpenChange={setSearching}
        tags={ordered}
        summaries={shownSummaries}
        actions={paletteActions}
        messageTexts={messageTexts}
        onSelectTag={onSelectTag}
      />
    </div>
  );
}

export function EmptyWorkspace({
  connected,
  onNewTag,
  switching,
  onSettings,
  localProblem,
  onLocal,
  starting,
  localUpgrade,
}: {
  connected?: boolean;
  /** The local Gateway runs an older release: the offer to restart it with the app's. */
  localUpgrade?: ReactNode;
  /** The app is starting this machine's stopped SuperTag services before it connects. */
  starting?: boolean;
  /** Opens the New Tag dialog, when this connection may create Tags. */
  onNewTag?(): void;
  switching?: boolean;
  onSettings?: SettingsAction;
  /** Why the local Gateway is unavailable, such as the command that starts it. */
  localProblem?: string;
  /** Connects to the local Gateway while it runs. */
  onLocal?(): void;
}) {
  return (
    <div className="work-area">
      <div className="empty">
        {starting ? (
          <p role="status">Starting SuperTag…</p>
        ) : switching ? (
          <p role="status">Connecting to Gateway…</p>
        ) : connected ? (
          <>
            <h2>No Tags available</h2>
            {onNewTag ? (
              <>
                <p>Create a Tag to start a conversation.</p>
                <Button className="primary" onClick={onNewTag}>
                  New Tag
                </Button>
              </>
            ) : (
              <p>Ask an operator to create a Tag for you.</p>
            )}
          </>
        ) : (
          <>
            <img src={mascot} alt="" className="empty-mascot" />
            <h2>Your Tags, in one place</h2>
            <p>Connect to a SuperTag Gateway to work with your persistent coding agents.</p>
            {localProblem && <p>{localProblem}</p>}
            {localUpgrade}
            {onLocal && !localUpgrade && (
              <Button className="primary" onClick={onLocal}>
                Connect to Local
              </Button>
            )}
            <Button
              variant={onLocal || localUpgrade ? "outline" : "default"}
              className={onLocal || localUpgrade ? "secondary" : "primary"}
              onClick={onSettings}
            >
              Add Gateway
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

interface WorkspaceProps {
  connectionId?: string;
  gateway: Gateway;
  initialTags: Tag[];
  selector(mode: SidebarMode): ReactNode;
  sidebarFooter?(mode: SidebarMode): ReactNode;
  /** Which Gateway the drafts are kept for across restarts. */
  draftScope: string;
  /** Creates Tags, when this connection may. */
  tagAdmin?: TagAdmin;
  /** Why this connection cannot create Tags. */
  newTagRefusal?: string;
  /** The Gateway and connection settings the command palette offers. */
  actions?: readonly PaletteAction[];
  switching: boolean;
  connectionError: string;
  onWriteChange(delta: 1 | -1): void;
  /** A request, such as from Settings, to show a Tag with its details panel open. */
  inspect?: { tagId: string; at: number };
}

export function Workspace({
  connectionId,
  gateway,
  initialTags,
  selector,
  sidebarFooter,
  draftScope,
  tagAdmin,
  newTagRefusal,
  actions,
  switching,
  connectionError,
  onWriteChange,
  inspect,
}: WorkspaceProps) {
  const [tags, setTags] = useState(initialTags);
  const [creatingTag, setCreatingTag] = useState(false);
  // The app opens on the Tag it showed last on this Gateway.
  const [selectedTag, setSelectedTag] = useState(
    () => cachedRoster(gateway)?.selectedTag ?? initialTags[0]?.tagId,
  );
  const chosen = useRef(false);
  useEffect(() => {
    void storedRoster(gateway).then((roster) => {
      if (roster?.selectedTag && !chosen.current) setSelectedTag(roster.selectedTag);
    });
  }, [gateway]);
  const selectTag = useCallback(
    (tagId: string) => {
      chosen.current = true;
      setSelectedTag(tagId);
      cacheRoster(gateway, { selectedTag: tagId });
    },
    [gateway],
  );
  useEffect(() => {
    if (inspect) selectTag(inspect.tagId);
  }, [inspect, selectTag]);
  const [drafts, updateDraft] = useDrafts(draftScope);
  // What the open conversation's own history says of it, the freshest for its row.
  const [summaries, setSummaries] = useState<Record<string, TagSummary>>({});
  const reportSummary = useCallback(
    (tagId: string, summary: TagSummary) =>
      setSummaries((prior) => ({ ...prior, [tagId]: summary })),
    [],
  );
  const [error, setError] = useState("");
  const watch = useGatewayWatch(nativeGateway.watch, connectionId);
  // Every conversation's row, from the cached list at once and then the Gateway, kept
  // current through the watch.
  const { conversations, fresh } = useConversationList(gateway, watch);
  // What waits on an operator: a Tag's approval requests show in its conversation, and mark its
  // row as needing you.
  const { inbox, refresh: refreshInbox } = useCoordination(gateway, watch, true);
  const waiting = useMemo(
    () => new Set(inbox.flatMap((item) => (item.approval ? [item.approval.tagId] : []))),
    [inbox],
  );
  const tag = tags.find((entry) => entry.tagId === selectedTag) ?? tags[0];
  const tagName = useCallback(
    (tagId: string) => {
      const named = tags.find((entry) => entry.tagId === tagId);
      return named?.name ?? named?.tagId ?? tagId;
    },
    [tags],
  );
  // A reply or question in a conversation not in view notifies; clicking it opens the Tag.
  useDesktopNotifications({
    conversations,
    fresh,
    openTagId: tag?.tagId,
    name: tagName,
    onOpen: selectTag,
    notifier: connectionId ? nativeNotifier : silentNotifier,
  });
  useConversationPrefetch(
    gateway,
    tags.map(({ tagId }) => tagId),
    tag?.tagId,
    watch,
  );

  const refreshTags = useCallback(
    async (signal: AbortSignal) => {
      try {
        const result = await gateway.tags();
        if (!signal.aborted) {
          setTags(result);
          setError("");
        }
      } catch (error) {
        if (!signal.aborted) setError(describe(error));
        return false;
      }
    },
    [gateway],
  );
  useWatchRefresh(refreshTags, rosterInterval, watch, rosterChanged);
  // Search reads the conversations the app keeps cached, without asking the Gateway.
  const messageTexts = useCallback(
    (tagId: string) => cachedMessageTexts(gateway, tagId),
    [gateway],
  );

  const events = useOrganization(gateway);
  const shell = {
    activity: gateway.organizationActivity && <ActivityFeed tags={tags} events={events} />,
    tags,
    selector,
    sidebarFooter,
    switching,
    connected: true,
    onSelectTag: selectTag,
    summaries: withActivity(
      events.rows,
      Object.fromEntries(
        conversations.map((conversation) => [
          conversation.tagId,
          {
            ...rowSummary(conversation),
            ...(conversation.tagId === tag?.tagId ? summaries[conversation.tagId] : {}),
            // The open conversation is read as it is shown.
            unread: conversation.tagId !== tag?.tagId && conversation.unreadCount > 0,
            ...(waiting.has(conversation.tagId) ? { asking: true } : {}),
          },
        ]),
      ),
    ),
    onNewTag: tagAdmin ? () => setCreatingTag(true) : undefined,
    newTagRefusal,
    actions,
    messageTexts,
    error: connectionError || error,
  };
  const openTagId = tag?.tagId;
  const approvals = useMemo(
    () => (openTagId ? tagApprovals(inbox, openTagId) : []),
    [inbox, openTagId],
  );
  const workspace = tag ? (
    <TagWorkspace
      key={tag.tagId}
      gateway={gateway}
      watch={watch}
      tag={tag}
      tagAdmin={tagAdmin}
      shell={shell}
      draft={drafts[tag.tagId] ?? { text: "" }}
      updateDraft={(update) => updateDraft(tag.tagId, update)}
      onSummary={reportSummary}
      onWriteChange={onWriteChange}
      asking={conversations.find((entry) => entry.tagId === tag.tagId)?.asking}
      approvals={approvals}
      onApprovalDecided={refreshInbox}
      inspectAt={inspect?.tagId === tag.tagId ? inspect.at : undefined}
    />
  ) : (
    <WorkspaceShell {...shell}>
      <EmptyWorkspace connected onNewTag={shell.onNewTag} />
    </WorkspaceShell>
  );
  return (
    <>
      {workspace}
      {tagAdmin && (
        <NewTagDialog
          admin={tagAdmin}
          open={creatingTag}
          onOpenChange={setCreatingTag}
          onCreated={(created) => {
            setTags((prior) =>
              prior.some((entry) => entry.tagId === created.tagId) ? prior : [...prior, created],
            );
            selectTag(created.tagId);
          }}
        />
      )}
    </>
  );
}

const DRAFTS_KEY = "supertag.desktop.drafts.";

/**
 * What the operator is writing to each Tag, kept across Tag switches. Unsent text is also kept
 * across restarts, per Gateway; a message on its way is not.
 */
function useDrafts(scope: string) {
  const key = DRAFTS_KEY + scope;
  const [drafts, setDrafts] = useState<Record<string, Draft>>(() => {
    try {
      const saved = JSON.parse(localStorage.getItem(key) ?? "{}") as Record<string, unknown>;
      return Object.fromEntries(
        Object.entries(saved)
          .filter((entry): entry is [string, string] => typeof entry[1] === "string")
          .map(([tagId, text]) => [tagId, { text }]),
      );
    } catch {
      return {};
    }
  });
  useEffect(() => {
    const texts = Object.fromEntries(
      Object.entries(drafts)
        .filter(([, draft]) => draft.text.trim())
        .map(([tagId, draft]) => [tagId, draft.text]),
    );
    try {
      if (Object.keys(texts).length) localStorage.setItem(key, JSON.stringify(texts));
      else localStorage.removeItem(key);
    } catch {
      // Without storage, drafts last until the window closes.
    }
  }, [key, drafts]);
  const update = useCallback(
    (tagId: string, change: (draft: Draft) => Draft) =>
      setDrafts((prior) => ({ ...prior, [tagId]: change(prior[tagId] ?? { text: "" }) })),
    [],
  );
  return [drafts, update] as const;
}

const rosterChanged = (update: WatchUpdate) => update.kind === "tag";

function TagWorkspace({
  gateway,
  watch,
  tag,
  tagAdmin,
  shell,
  draft,
  updateDraft,
  onSummary,
  onWriteChange,
  asking,
  approvals,
  onApprovalDecided,
  inspectAt,
}: {
  gateway: Gateway;
  watch?: WatchFeed;
  tag: Tag;
  tagAdmin?: TagAdmin;
  shell: Omit<ShellProps, "children">;
  draft: Draft;
  updateDraft(update: (draft: Draft) => Draft): void;
  onSummary(tagId: string, summary: TagSummary): void;
  onWriteChange(delta: 1 | -1): void;
  asking?: boolean;
  approvals: readonly PendingApproval[];
  onApprovalDecided(): void;
  /** When its details panel was asked for from outside. */
  inspectAt?: number;
}) {
  const tagId = tag.tagId;
  const [details, setDetails] = useState(false);
  const toggleDetails = useCallback(() => setDetails((prior) => !prior), []);
  useEffect(() => {
    if (inspectAt !== undefined) setDetails(true);
  }, [inspectAt]);
  return (
    <WorkspaceShell {...shell} tag={tag} detailsOpen={details} onTagDetails={toggleDetails}>
      {(header) => (
        <ConversationPane
          header={header}
          key={tagId}
          gateway={gateway}
          watch={watch}
          tag={tag}
          tagAdmin={tagAdmin}
          draft={draft}
          updateDraft={updateDraft}
          onSummary={(summary) => onSummary(tagId, summary)}
          onWriteChange={onWriteChange}
          asking={asking}
          approvals={approvals}
          onApprovalDecided={onApprovalDecided}
          details={details}
          onCloseDetails={() => setDetails(false)}
        />
      )}
    </WorkspaceShell>
  );
}
