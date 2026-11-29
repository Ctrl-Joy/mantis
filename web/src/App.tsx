import { lazy, Suspense, useEffect } from "react";
import { Navigate, Outlet, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { useMe } from "./api/hooks";
import { setUnauthorizedHandler } from "./api/client";
import { AppShell } from "./components/shell/AppShell";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { Spinner, ErrorState } from "./components/ui";
import { MantisMark } from "./components/domain";
import { LoginPage } from "./pages/LoginPage";
import { OverviewPage } from "./pages/OverviewPage";
import { ReposPage } from "./pages/ReposPage";
import { PullsPage } from "./pages/PullsPage";
import { IssuesPage } from "./pages/IssuesPage";
import { KnowledgePage } from "./pages/KnowledgePage";
import { RulesPage } from "./pages/RulesPage";
import { TeamPage } from "./pages/TeamPage";
import { IntegrationsPage } from "./pages/IntegrationsPage";
import { SettingsPage } from "./pages/SettingsPage";
import { NotFoundPage } from "./pages/NotFoundPage";
import { ReviewRedirect } from "./pages/ReviewRedirect";

// Heavier routes are split out (Monaco, Mermaid, Recharts).
const RepoWorkspace = lazy(() => import("./pages/repo/RepoWorkspace"));
const PullWorkspace = lazy(() => import("./pages/pull/PullWorkspace"));
const AnalyticsPage = lazy(() => import("./pages/AnalyticsPage"));

function FullPageSpinner() {
  return (
    <div className="flex h-full items-center justify-center gap-2 text-fg-muted">
      <MantisMark className="h-5 w-5" />
      <Spinner />
    </div>
  );
}

function RequireAuth() {
  const me = useMe();
  const loc = useLocation();
  const nav = useNavigate();
  useEffect(() => {
    setUnauthorizedHandler(() => nav(`/login?next=${encodeURIComponent(loc.pathname + loc.search)}`, { replace: true }));
    return () => setUnauthorizedHandler(null);
  }, [nav, loc.pathname, loc.search]);

  if (me.isPending) return <FullPageSpinner />;
  if (me.error) {
    const status = (me.error as { status?: number }).status;
    if (status === 401 || status === 403) return <Navigate to={`/login?next=${encodeURIComponent(loc.pathname + loc.search)}`} replace />;
    return (
      <div className="mx-auto mt-24 max-w-lg px-4">
        <ErrorState error={me.error} title="Could not load your session" onRetry={() => me.refetch()} />
      </div>
    );
  }
  return (
    <AppShell me={me.data}>
      <ErrorBoundary resetKey={loc.pathname}>
        <Suspense fallback={<FullPageSpinner />}>
          <Outlet />
        </Suspense>
      </ErrorBoundary>
    </AppShell>
  );
}

export function App() {
  return (
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      <Route element={<RequireAuth />}>
        <Route index element={<OverviewPage />} />
        <Route path="repos" element={<ReposPage />} />
        <Route path="repos/:id/*" element={<RepoWorkspace />} />
        <Route path="pulls" element={<PullsPage />} />
        <Route path="pulls/:id" element={<PullWorkspace />} />
        {/* GitHub comments link here: /reviews/:id?finding=:finding_id */}
        <Route path="reviews/:id" element={<ReviewRedirect />} />
        <Route path="issues" element={<IssuesPage />} />
        <Route path="knowledge" element={<KnowledgePage />} />
        <Route path="analytics" element={<AnalyticsPage />} />
        <Route path="rules" element={<RulesPage />} />
        <Route path="team" element={<TeamPage />} />
        <Route path="integrations" element={<IntegrationsPage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  );
}
