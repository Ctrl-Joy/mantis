import { ChevronDown, ClipboardCopy, Download, ExternalLink, Globe, Terminal, Wrench } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useFindingFix } from "@/api/hooks";
import type { FindingFix } from "@/api/types";
import { copyText, downloadText } from "@/lib/clipboard";
import { cn } from "@/lib/format";
import { Button, InlineError, Spinner } from "./ui";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "./ui/dropdown-menu";

/** The desktop deeplink, or the web form when the server did not return one. */
export function cursorHref(fix: Pick<FindingFix, "cursor_url" | "cursor_web_url">): string {
  return fix.cursor_url || fix.cursor_web_url;
}

export interface FixMenuProps {
  findingId: string;
  /** Opens the menu once after mount (GitHub deep link). */
  autoOpen?: boolean;
  /** Called when an `autoOpen` request has been honoured. */
  onAutoOpened?: () => void;
  /** Icon-only trigger for dense tables. */
  compact?: boolean;
  align?: "start" | "end";
  className?: string;
}

/**
 * "Fix" hand-off menu (Cursor Bugbot / Greptile style): open the prompt in Cursor, copy it
 * or a Claude Code command, or download a `git apply`-able patch. The fix is fetched lazily
 * the first time the menu opens.
 */
export function FixMenu({ findingId, autoOpen, onAutoOpened, compact, align = "start", className }: FixMenuProps) {
  const [open, setOpen] = useState(false);
  const fix = useFindingFix(findingId, open);
  const [note, setNote] = useState<{ text: string; ok: boolean } | null>(null);
  const noteTimer = useRef<number | null>(null);

  useEffect(() => {
    if (!autoOpen) return;
    // Let the thread scroll into view first so the menu is positioned next to it.
    const t = window.setTimeout(() => {
      setOpen(true);
      onAutoOpened?.();
    }, 250);
    return () => window.clearTimeout(t);
  }, [autoOpen, onAutoOpened]);
  useEffect(() => () => { if (noteTimer.current) window.clearTimeout(noteTimer.current); }, []);

  const flash = (text: string, ok = true) => {
    setNote({ text, ok });
    if (noteTimer.current) window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(null), 2500);
  };
  const copy = async (text: string, what: string) => {
    const ok = await copyText(text);
    flash(ok ? `${what} copied` : "Copy failed — clipboard blocked", ok);
  };

  const f = fix.data;
  return (
    // Stops clicks (also those bubbling from the portalled menu) reaching clickable table rows.
    <span className={cn("relative inline-flex items-center", className)} onClick={(e) => e.stopPropagation()}>
      <DropdownMenu open={open} onOpenChange={setOpen} modal={false}>
        <DropdownMenuTrigger asChild>
          {compact ? (
            <Button size="sm" variant="ghost" aria-label="Fix" title="Fix with a coding agent" className="px-1.5">
              <Wrench className="h-3.5 w-3.5" />
              <ChevronDown className="h-3 w-3 text-fg-subtle" />
            </Button>
          ) : (
            <Button size="sm" icon={<Wrench className="h-3.5 w-3.5" />} aria-label="Fix">
              Fix
              <ChevronDown className="h-3 w-3 text-fg-subtle" />
            </Button>
          )}
        </DropdownMenuTrigger>
        <DropdownMenuContent align={align} className="w-[264px]" onClick={(e) => e.stopPropagation()}>
          <DropdownMenuLabel>Fix with a coding agent</DropdownMenuLabel>
          {fix.isLoading ? (
            <div className="flex items-center gap-2 px-2 py-1.5 text-xs text-fg-muted">
              <Spinner className="h-3.5 w-3.5" />
              Preparing the fix prompt…
            </div>
          ) : fix.error ? (
            <div className="px-2 py-1.5"><InlineError error={fix.error} /></div>
          ) : f ? (
            <>
              <DropdownMenuItem asChild>
                <a href={cursorHref(f)}>
                  <ExternalLink className="h-3.5 w-3.5 text-fg-subtle" />
                  Open in Cursor
                </a>
              </DropdownMenuItem>
              {f.cursor_url && f.cursor_web_url && (
                <DropdownMenuItem asChild>
                  <a href={f.cursor_web_url} target="_blank" rel="noreferrer">
                    <Globe className="h-3.5 w-3.5 text-fg-subtle" />
                    Open in Cursor on the web
                  </a>
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onSelect={() => void copy(f.prompt, "Prompt")}>
                <ClipboardCopy className="h-3.5 w-3.5 text-fg-subtle" />
                Copy prompt
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void copy(f.claude_code_command, "Command")}>
                <Terminal className="h-3.5 w-3.5 text-fg-subtle" />
                Copy Claude Code command
              </DropdownMenuItem>
              {f.patch !== null && (
                <DropdownMenuItem
                  onSelect={() => {
                    downloadText(f.patch_filename, f.patch!);
                    flash(`Saved ${f.patch_filename}`);
                  }}
                >
                  <Download className="h-3.5 w-3.5 text-fg-subtle" />
                  Download patch
                  <span className="ml-auto font-mono text-[10px] text-fg-subtle">git apply</span>
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <p className="px-2 pb-1 pt-0.5 text-2xs leading-4 text-fg-subtle">
                For <code className="font-mono text-fg-muted">{f.branch}</code> at <code className="font-mono text-fg-muted">{f.head_sha.slice(0, 7)}</code>.
                {f.patch === null && " No patch: this finding has no concrete replacement."} Prompts are pre-filled, never run automatically.
              </p>
            </>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
      <span role="status" aria-live="polite" className={cn("pointer-events-none absolute right-full top-1/2 mr-1.5 -translate-y-1/2 whitespace-nowrap rounded bg-panel px-1 text-xs", note?.ok === false ? "text-sev-critical" : "text-accent")}>
        {note?.text}
      </span>
    </span>
  );
}
