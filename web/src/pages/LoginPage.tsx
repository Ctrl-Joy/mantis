import { useState } from "react";
import { Github, LogIn } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { useDevLogin } from "@/api/hooks";
import { API_BASE } from "@/api/client";
import { Button, InlineError, Input } from "@/components/ui";
import { MantisMark } from "@/components/domain";

export function LoginPage() {
  const [params] = useSearchParams();
  const next = params.get("next") || "/";
  const safeNext = next.startsWith("/") && !next.startsWith("//") ? next : "/";
  const nav = useNavigate();
  const dev = useDevLogin();
  const [login, setLogin] = useState("");
  const oauthError = params.get("error");

  return (
    <div className="flex min-h-full items-center justify-center bg-subtle px-4">
      <div className="w-full max-w-[360px]">
        <div className="mb-6 flex items-center gap-2.5">
          <MantisMark className="h-8 w-8" />
          <div>
            <div className="text-base font-semibold tracking-tight">MANTIS</div>
            <div className="text-xs text-fg-muted">Multi-Agent Navigation, Testing & Inspection</div>
          </div>
        </div>
        <div className="rounded-md border border-border bg-panel p-5 space-y-4">
          <div>
            <h1 className="text-sm font-semibold">Sign in</h1>
            <p className="mt-0.5 text-xs text-fg-muted">Understand the code. Investigate the change. Catch what others miss.</p>
          </div>
          {oauthError && <p role="alert" className="text-xs text-sev-critical">GitHub sign-in failed: {oauthError}</p>}
          <a
            href={`${API_BASE}/auth/github/login?next=${encodeURIComponent(safeNext)}`}
            className="flex h-9 w-full items-center justify-center gap-2 rounded border border-fg bg-fg text-bg text-sm font-medium hover:opacity-90"
          >
            <Github className="h-4 w-4" />
            Continue with GitHub
          </a>
          <p className="text-2xs text-fg-subtle">
            GitHub asks which account to use. To add another account, choose <i>Use a different account</i> there, or sign out of github.com first.
          </p>
          <div className="flex items-center gap-3 text-2xs uppercase tracking-wide text-fg-subtle">
            <span className="h-px flex-1 bg-border" />
            or, for local development
            <span className="h-px flex-1 bg-border" />
          </div>
          <form
            className="space-y-2"
            onSubmit={(e) => {
              e.preventDefault();
              dev.mutate(login.trim() || undefined, { onSuccess: () => nav(safeNext, { replace: true }) });
            }}
          >
            <Input aria-label="Dev login name (optional)" placeholder="login (optional)" value={login} onChange={(e) => setLogin(e.target.value)} />
            <Button type="submit" className="w-full h-9" loading={dev.isPending} icon={<LogIn className="h-4 w-4" />}>
              Dev login
            </Button>
            {dev.error ? (
              <div className="pt-1">
                <InlineError error={dev.error} />
                <p className="mt-1 text-2xs text-fg-subtle">Dev login is only available when the server runs with MANTIS_AUTH_MODE=dev.</p>
              </div>
            ) : null}
          </form>
        </div>
      </div>
    </div>
  );
}
