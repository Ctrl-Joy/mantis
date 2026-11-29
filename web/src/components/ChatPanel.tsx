import { Bot, FileCode2, MessageSquarePlus, Send, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { useAsk, useChatThread, useChatThreads, useDeleteChatThread } from "@/api/hooks";
import type { ChatMessage, ChatSource } from "@/api/types";
import { TimeAgo } from "./domain";
import { Markdown } from "./Markdown";
import { Button, EmptyState, ErrorState, IconButton, InlineError, SkeletonRows } from "./ui";
import { cn } from "@/lib/format";

const REPO_SUGGESTIONS = ["What does this repository do?", "Where is authentication handled?", "How is the database accessed?", "Which parts have no tests?"];
const PR_SUGGESTIONS = ["Explain this pull request in simple words", "What could this change break?", "Why did MANTIS flag these findings?", "Is anything missing a test?"];

/** Links each `[path:12-20]` citation to the Files tab at that line, but only
 * when it points at code the answer was grounded in (`sources`); anything else
 * is shown as unverified plain text, never as a link. */
export function linkCitations(text: string, repoId: string, sources: ChatSource[]): string {
  // Code (fenced blocks, inline spans) is matched first and kept as is, so a quoted
  // slice like `items[start:10]` is never taken for a citation.
  return text.replace(/(```[\s\S]*?(?:```|$)|`[^`\n]*`)|\[`?([^\]\s`]+?)`?:(\d+)(?:-(\d+))?\](?!\()/g, (m, code: string | undefined, path: string, a: string, b?: string) => {
    if (code) return m;
    const label = b && b !== a ? `${path}:${a}-${b}` : `${path}:${a}`;
    const [lo, hi] = [Number(a), Number(b ?? a)];
    // The whole cited range must lie inside one retrieved source.
    const grounded = sources.some((s) => s.path === path && s.start_line <= Math.min(lo, hi) && s.end_line >= Math.max(lo, hi));
    return grounded ? `[${label}](/repos/${repoId}/files?path=${encodeURIComponent(path)}&line=${a})` : `\`${label}\` (unverified)`;
  });
}

const fileLink = (repoId: string, s: ChatSource) => `/repos/${repoId}/files?path=${encodeURIComponent(s.path)}&line=${s.start_line}`;

function Answer({ m, repoId, onRetry }: { m: ChatMessage; repoId: string; onRetry: () => void }) {
  if (m.status === "pending") {
    return (
      <div className="flex items-center gap-2 text-sm text-fg-muted" role="status">
        <span className="h-2 w-2 animate-pulse rounded-full bg-accent" />
        Searching the code and writing an answer…
      </div>
    );
  }
  if (m.status === "failed") {
    return (
      <div className="text-sm">
        <p className="text-sev-critical">MANTIS could not answer: {m.error ?? "unknown error"}</p>
        <button type="button" className="mt-1 text-xs text-accent hover:underline" onClick={onRetry}>Ask again</button>
      </div>
    );
  }
  const mock = m.providers.some((p) => p.startsWith("mock:"));
  const sources = m.sources ?? [];
  return (
    <div className="space-y-2">
      {mock && <p className="text-2xs text-sev-medium">No AI model is configured: this lists the most relevant code instead of a written answer.</p>}
      <Markdown className="text-sm">{linkCitations(m.content, repoId, sources)}</Markdown>
      {sources.length > 0 && (
        <div className="flex flex-wrap gap-1.5 pt-1" aria-label="Sources">
          {sources.slice(0, 8).map((s) => (
            <Link
              key={`${s.path}:${s.start_line}`}
              to={fileLink(repoId, s)}
              className={cn("inline-flex max-w-full items-center gap-1 truncate rounded border px-1.5 py-0.5 font-mono text-2xs hover:bg-muted", s.cited ? "border-accent/50 text-fg" : "border-border text-fg-muted")}
              title={s.cited ? "Cited in the answer" : "Retrieved while answering"}
            >
              <FileCode2 className="h-3 w-3 shrink-0" />
              {s.path}:{s.start_line}–{s.end_line}
            </Link>
          ))}
        </div>
      )}
    </div>
  );
}

type Threads = ReturnType<typeof useChatThreads>;

/** Desktop: the list of conversations, with New and Delete. */
function ConversationList({ threads, active, onSelect, onDelete }: { threads: Threads; active: string | null; onSelect: (id: string | null) => void; onDelete: (id: string) => void }) {
  return (
    <aside className="hidden w-60 shrink-0 flex-col border-r border-border md:flex" aria-label="Conversations">
      <div className="flex items-center justify-between border-b border-border px-3 h-10">
        <span className="text-xs font-medium text-fg-muted">Conversations</span>
        <IconButton label="New question" onClick={() => onSelect(null)}><MessageSquarePlus className="h-4 w-4" /></IconButton>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {threads.isLoading ? <div className="p-2"><SkeletonRows rows={4} cols={1} /></div> : threads.error ? <div className="p-2"><ErrorState error={threads.error} compact /></div> : (
          <ul>
            {(threads.data ?? []).map((t) => (
              <li key={t.id} className={cn("group flex items-center gap-1 px-3 py-2 text-xs hover:bg-muted", active === t.id && "bg-muted")}>
                <button type="button" className="min-w-0 flex-1 text-left" onClick={() => onSelect(t.id)}>
                  <div className="truncate">{t.title}</div>
                  <div className="text-2xs text-fg-subtle">{t.origin !== "dashboard" ? `from ${t.origin} · ` : ""}<TimeAgo iso={t.updated_at} /></div>
                </button>
                <IconButton label="Delete conversation" className="opacity-0 group-hover:opacity-100" onClick={() => onDelete(t.id)}><Trash2 className="h-3.5 w-3.5" /></IconButton>
              </li>
            ))}
            {threads.data?.length === 0 && <li className="px-3 py-4 text-2xs text-fg-subtle">No questions yet.</li>}
          </ul>
        )}
      </div>
    </aside>
  );
}

/** Narrow screens: the conversation list is hidden, so offer a picker and a New button. */
function MobileConversationBar({ threads, active, onSelect }: { threads: Threads; active: string | null; onSelect: (id: string | null) => void }) {
  return (
    <div className="flex items-center gap-2 border-b border-border px-3 py-2 md:hidden">
      <select aria-label="Conversation" className="h-8 min-w-0 flex-1 rounded border border-border bg-bg px-2 text-xs" value={active ?? ""} onChange={(e) => onSelect(e.target.value || null)}>
        <option value="">New question</option>
        {(threads.data ?? []).map((t) => (
          <option key={t.id} value={t.id}>{t.title}</option>
        ))}
      </select>
      <Button size="sm" icon={<MessageSquarePlus className="h-3.5 w-3.5" />} onClick={() => onSelect(null)}>New</Button>
    </div>
  );
}

/** The conversation's messages; `onRetry` gets the question a failed answer replied to. */
function MessageList({ messages, repoId, onRetry }: { messages: ChatMessage[]; repoId: string; onRetry: (question: string) => void }) {
  const questionFor = (i: number) => messages.slice(0, i).reverse().find((m) => m.role === "user")?.content;
  return (
    <ol className="space-y-5">
      {messages.map((m, i) => (
        <li key={m.id} className={cn("flex gap-3", m.role === "user" && "justify-end")}>
          {m.role === "assistant" && <span className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-accent/15 text-accent"><Bot className="h-3.5 w-3.5" /></span>}
          <div className={cn("min-w-0", m.role === "user" ? "max-w-[80%] rounded-lg bg-muted px-3 py-2 text-sm whitespace-pre-wrap" : "flex-1")}>
            {m.role === "user" ? m.content : <Answer m={m} repoId={repoId} onRetry={() => { const q = questionFor(i); if (q) onRetry(q); }} />}
          </div>
        </li>
      ))}
    </ol>
  );
}

function Composer({ draft, setDraft, placeholder, busy, sending, error, onSend }: { draft: string; setDraft: (d: string) => void; placeholder: string; busy: boolean; sending: boolean; error: unknown; onSend: () => void }) {
  return (
    <form className="border-t border-border p-3" onSubmit={(e) => { e.preventDefault(); onSend(); }}>
      <div className="flex items-end gap-2">
        <textarea
          aria-label="Your question"
          className="min-h-[40px] max-h-40 flex-1 resize-y rounded border border-border bg-bg px-3 py-2 text-sm outline-none focus:border-accent"
          placeholder={placeholder}
          value={draft}
          maxLength={2000}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            // Enter while an IME is composing confirms the candidate; it must not send.
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              onSend();
            }
          }}
        />
        <Button type="submit" variant="primary" icon={<Send className="h-3.5 w-3.5" />} disabled={draft.trim().length < 2 || busy} loading={sending}>Ask</Button>
      </div>
      <div className="mt-1.5 flex items-center justify-between gap-2">
        <InlineError error={error} />
        <span className="ml-auto text-2xs text-fg-subtle">Enter to send · Shift+Enter for a new line · each answer uses AI credits</span>
      </div>
    </form>
  );
}

/** "Ask MANTIS": questions about a repository, or one pull request when `prId` is set. */
export function ChatPanel({ repoId, repoName, prId }: { repoId: string; repoName: string; prId?: string | null }) {
  const threads = useChatThreads(repoId, prId);
  const [active, setActive] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  // The conversation shown now, read when a request finishes (state in the callback would be stale).
  const activeRef = useRef<string | null>(null);
  activeRef.current = active;
  const thread = useChatThread(active);
  const ask = useAsk(repoId);
  const del = useDeleteChatThread(repoId);
  const end = useRef<HTMLDivElement>(null);
  const messages = thread.data?.messages ?? [];
  const pending = messages.some((m) => m.status === "pending");

  useEffect(() => {
    end.current?.scrollIntoView?.({ block: "end" });
  }, [messages.length, pending]);

  const send = (question: string) => {
    const q = question.trim();
    if (q.length < 2 || ask.isPending || pending) return;
    const startedIn = active;
    ask.mutate(
      { question: q, thread_id: active, pr_id: active ? null : prId ?? null },
      {
        onSuccess: (r) => {
          // Don't pull the user back if they opened another conversation meanwhile.
          if (activeRef.current === startedIn) setActive(r.thread_id);
          // Only clear the box if it still holds the question that was sent.
          setDraft((d) => (d.trim() === q ? "" : d));
        },
      },
    );
  };
  // Each delete clears its own selection when it finishes (per-call mutate callbacks are
  // dropped when another delete starts), reading the open conversation at completion.
  const remove = (id: string) => {
    del
      .mutateAsync(id)
      .then(() => {
        if (activeRef.current === id) setActive(null);
      })
      // The failure is kept in `del.error` and shown under the composer.
      .catch(() => undefined);
  };
  const suggestions = prId ? PR_SUGGESTIONS : REPO_SUGGESTIONS;

  return (
    <div className="flex h-full min-h-[480px] overflow-hidden rounded border border-border bg-bg">
      <ConversationList threads={threads} active={active} onSelect={setActive} onDelete={remove} />
      <section className="flex min-w-0 flex-1 flex-col" aria-label="Ask MANTIS">
        <MobileConversationBar threads={threads} active={active} onSelect={setActive} />
        <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
          {!active ? (
            <EmptyState
              icon={<Bot className="h-6 w-6" />}
              title={prId ? "Ask about this pull request" : `Ask about ${repoName}`}
              description="MANTIS searches the indexed code and answers with links to the exact files and lines. Answers come only from this repository's code."
              action={
                <div className="flex flex-wrap justify-center gap-2">
                  {suggestions.map((s) => (
                    <button key={s} type="button" className="rounded-full border border-border px-3 py-1 text-xs hover:bg-muted" onClick={() => send(s)}>{s}</button>
                  ))}
                </div>
              }
            />
          ) : thread.isLoading ? (
            <SkeletonRows rows={4} cols={1} />
          ) : thread.error ? (
            <ErrorState error={thread.error} compact />
          ) : (
            <MessageList messages={messages} repoId={repoId} onRetry={send} />
          )}
          <div ref={end} />
        </div>
        <Composer
          draft={draft}
          setDraft={setDraft}
          placeholder={active ? "Ask a follow-up…" : prId ? "Ask about this pull request…" : "Ask about this repository…"}
          busy={pending}
          sending={ask.isPending}
          error={ask.error ?? del.error}
          onSend={() => send(draft)}
        />
      </section>
    </div>
  );
}
