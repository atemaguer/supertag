import type { Gateway, RunFileEntry, RunFilesPlace } from "@supertag/client/model";
import { describe } from "@supertag/client/model";
import { ArrowLeft, File, FileText, Folder, FolderOpen, Link2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { sessionBranch } from "../lib/session-branch";
import { CopyText } from "./conversation-entry";
import { Button } from "./ui/button";

/** How often a running Run's listing is read again. */
const LIVE_INTERVAL = 3_000;

/** A size in words: `512 B`, `4.0 KB`, `1.2 MB`. */
export function sizeWords(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * A Run's files, read where they live. When the Run executes on this machine, the app lists its
 * checkout and opens text files read-only; binary files are listed only. Otherwise it says why the
 * files can't be read here. No file passes through SuperTag's servers.
 */
export function RunFiles({
  gateway,
  runId,
  session,
}: {
  gateway: Gateway;
  runId: string;
  /** The Run's Tag and Session, to name the branch its finished work is on. */
  session?: { tagId: string; sessionId: string };
}) {
  const [branch, setBranch] = useState<string>();
  const tagId = session?.tagId;
  const sessionId = session?.sessionId;
  useEffect(() => {
    if (!tagId || !sessionId) return;
    let cancelled = false;
    sessionBranch(tagId, sessionId).then(
      (name) => !cancelled && setBranch(name),
      () => {},
    );
    return () => {
      cancelled = true;
    };
  }, [tagId, sessionId]);
  const [place, setPlace] = useState<RunFilesPlace>();
  const [folder, setFolder] = useState("");
  const [entries, setEntries] = useState<RunFileEntry[]>();
  const [open, setOpen] = useState<{ path: string; text: string }>();
  const [error, setError] = useState("");

  useEffect(() => {
    if (!gateway.locateRunFiles) return;
    let cancelled = false;
    gateway
      .locateRunFiles(runId)
      .then((next) => !cancelled && setPlace(next))
      .catch((error) => !cancelled && setError(describe(error)));
    return () => {
      cancelled = true;
    };
  }, [gateway, runId]);

  const list = useCallback(async () => {
    if (!place?.local || !gateway.listRunFiles) return;
    try {
      setEntries(await gateway.listRunFiles(runId, folder));
      setError("");
    } catch (error) {
      setError(describe(error));
    }
  }, [gateway, runId, folder, place]);

  useEffect(() => {
    void list();
    if (!place?.live) return;
    const timer = setInterval(() => void list(), LIVE_INTERVAL);
    return () => clearInterval(timer);
  }, [list, place]);

  async function view(entry: RunFileEntry) {
    if (entry.kind === "directory") {
      setFolder(entry.path);
      setEntries(undefined);
      return;
    }
    if (!entry.text || !gateway.readRunFile) return;
    try {
      const file = await gateway.readRunFile(runId, entry.path);
      setOpen({ path: file.path, text: file.text });
      setError("");
    } catch (error) {
      setError(describe(error));
    }
  }

  function up() {
    setFolder(folder.split("/").slice(0, -1).join("/"));
    setEntries(undefined);
  }

  if (!gateway.locateRunFiles) return null;
  const reveal = gateway.revealRunFile;
  return (
    <section className="details-section run-files" aria-labelledby="run-files-heading">
      <h3 id="run-files-heading">Files</h3>
      {error && (
        <p className="activity-status" role="status">
          {error}
        </p>
      )}
      {!place && !error && <p className="activity-status">Finding the files…</p>}
      {place && !place.local && (
        <p className="activity-status" role="status">
          {place.reason}
        </p>
      )}
      {place && !place.live && branch && <BranchHint branch={branch} />}
      {place?.local && open && (
        <div className="run-file-view">
          <div className="run-file-bar">
            <Button
              variant="ghost"
              size="icon"
              className="icon-button"
              aria-label="Back to the files"
              onClick={() => setOpen(undefined)}
            >
              <ArrowLeft size={14} aria-hidden />
            </Button>
            <span className="run-file-path" title={open.path}>
              {open.path}
            </span>
            {reveal && (
              <Button
                variant="ghost"
                size="icon"
                className="icon-button"
                aria-label={`Show ${open.path} in Finder`}
                title="Show in Finder"
                onClick={() => void reveal(runId, open.path)}
              >
                <FolderOpen size={14} aria-hidden />
              </Button>
            )}
          </div>
          <pre className="run-file-text">{open.text}</pre>
        </div>
      )}
      {place?.local && !open && (
        <>
          {folder && (
            <button type="button" className="run-file-up" onClick={up}>
              <ArrowLeft size={12} aria-hidden /> {folder}
            </button>
          )}
          {entries?.length === 0 && <p className="activity-status">This folder is empty.</p>}
          <ul className="run-file-list" aria-label="Run files">
            {entries?.map((entry) => {
              const Icon =
                entry.kind === "directory"
                  ? Folder
                  : entry.kind === "link"
                    ? Link2
                    : entry.text
                      ? FileText
                      : File;
              const opens = entry.kind === "directory" || entry.text;
              const note =
                entry.kind === "link"
                  ? "link"
                  : entry.kind === "file" && !entry.text
                    ? `binary · ${sizeWords(entry.size)}`
                    : entry.kind === "file"
                      ? sizeWords(entry.size)
                      : "";
              return (
                <li key={entry.path}>
                  <button
                    type="button"
                    className="run-file"
                    disabled={!opens}
                    title={opens ? entry.path : "Binary files and links are listed only"}
                    onClick={() => void view(entry)}
                  >
                    <Icon size={13} aria-hidden />
                    <span className="run-file-name">{entry.name}</span>
                    {note && <small>{note}</small>}
                  </button>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}

/**
 * Where a finished Run's work is: its Session's branch, in the repository of the Workspace the
 * Tag works in, with commands to copy. A Run that made no commit leaves no branch.
 */
function BranchHint({ branch }: { branch: string }) {
  const commands = [`git diff main...${branch}`, `git checkout ${branch}`];
  return (
    <div className="branch-hint">
      <p className="activity-status">
        In the Workspace's repository, see what it committed, or check it out:
      </p>
      {commands.map((command) => (
        <div className="branch-command" key={command}>
          <code title={command}>{command}</code>
          <CopyText text={command} label="Copy command" />
        </div>
      ))}
    </div>
  );
}
