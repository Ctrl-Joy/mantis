import { useMutation, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { api } from "./client";
import type {
  AgentEventRecord,
  AiSettings,
  AnalyticsOverview,
  Branch,
  ChangeSet,
  ConnectRepoRequest,
  FeedbackKind,
  FileContent,
  FindingFix,
  FindingListItem,
  FindingRecord,
  FindingStatus,
  GraphResponse,
  Health,
  IndexRun,
  IntegrationsResponse,
  ChatMessage,
  ChatThread,
  GithubOpenPull,
  GithubUserReposResponse,
  Job,
  KnowledgeDoc,
  LearningResetResult,
  LearningResetScope,
  LocalPullRequest,
  Me,
  Member,
  Org,
  PullRequest,
  Repository,
  RepositoryDetail,
  Review,
  ReviewConfig,
  Role,
  Rule,
  RuleInput,
  SearchHit,
  Symbol,
  TestRun,
  Timeseries,
  TimeseriesMetric,
  TreeEntry,
} from "./types";

export const qk = {
  me: ["me"] as const,
  org: ["org"] as const,
  members: ["org", "members"] as const,
  repos: ["repos"] as const,
  repo: (id: string) => ["repos", id] as const,
  indexRuns: (id: string) => ["repos", id, "index-runs"] as const,
  tree: (id: string) => ["repos", id, "tree"] as const,
  file: (id: string, path: string, ref?: string) => ["repos", id, "file", path, ref ?? ""] as const,
  symbols: (id: string, q: string, path: string) => ["repos", id, "symbols", q, path] as const,
  graph: (id: string, key: string, depth: number) => ["repos", id, "graph", key, depth] as const,
  search: (id: string, q: string) => ["repos", id, "search", q] as const,
  branches: (id: string) => ["repos", id, "branches"] as const,
  knowledge: (id: string) => ["repos", id, "knowledge"] as const,
  knowledgeDoc: (id: string, slug: string) => ["repos", id, "knowledge", slug] as const,
  pulls: (f: object) => ["pulls", f] as const,
  pull: (id: string) => ["pull", id] as const,
  diff: (id: string) => ["pull", id, "diff"] as const,
  pullReviews: (id: string) => ["pull", id, "reviews"] as const,
  review: (id: string) => ["review", id] as const,
  taskEvents: (rid: string, tid: string) => ["review", rid, "tasks", tid] as const,
  testRuns: (rid: string) => ["review", rid, "test-runs"] as const,
  findings: (f: object) => ["findings", f] as const,
  findingFix: (id: string) => ["findings", id, "fix"] as const,
  rules: (repo?: string) => ["rules", repo ?? ""] as const,
  analytics: (f: object) => ["analytics", f] as const,
  timeseries: (m: string, f: object) => ["analytics", "ts", m, f] as const,
  integrations: ["integrations"] as const,
  settings: ["settings"] as const,
  aiSettings: ["settings", "ai"] as const,
  jobs: (status?: string) => ["jobs", status ?? ""] as const,
  health: ["health"] as const,
};

const enc = encodeURIComponent;

// ───── auth / org ─────
export const useMe = () =>
  useQuery({ queryKey: qk.me, queryFn: () => api.get<Me>("/auth/me"), retry: false, staleTime: 60_000 });

export function useDevLogin() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (login?: string) => api.post<Me>("/auth/dev-login", login ? { login } : {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: qk.me }),
  });
}

export function useLogout() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post<unknown>("/auth/logout"),
    onSuccess: () => qc.clear(),
  });
}

export const useOrg = () => useQuery({ queryKey: qk.org, queryFn: () => api.get<Org>("/org") });
export const useMembers = () =>
  useQuery({ queryKey: qk.members, queryFn: () => api.list<Member>("/org/members") });

function useInvalidate() {
  const qc = useQueryClient();
  return (...keys: QueryKey[]) => Promise.all(keys.map((k) => qc.invalidateQueries({ queryKey: k })));
}

export function useInviteMember() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (b: { login: string; role: Role }) => api.post<Member>("/org/members", b),
    onSuccess: () => inv(qk.members),
  });
}
export function useUpdateMember() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ userId, role }: { userId: string; role: Role }) =>
      api.patch<Member>(`/org/members/${enc(userId)}`, { role }),
    onSuccess: () => inv(qk.members),
  });
}
export function useRemoveMember() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (userId: string) => api.del<unknown>(`/org/members/${enc(userId)}`),
    onSuccess: () => inv(qk.members),
  });
}

// ───── repos ─────
export const useRepos = () => useQuery({ queryKey: qk.repos, queryFn: () => api.list<Repository>("/repos") });
export const useRepo = (id: string) =>
  useQuery({ queryKey: qk.repo(id), queryFn: () => api.get<RepositoryDetail>(`/repos/${enc(id)}`), enabled: !!id });

export const useGithubUserRepos = (enabled = true) =>
  useQuery({ queryKey: ["github", "repos"], queryFn: () => api.get<GithubUserReposResponse>("/github/repos"), enabled, staleTime: 60_000 });

export const useGithubPulls = (repoId: string, enabled = true) =>
  useQuery({
    queryKey: ["repos", repoId, "github-pulls"],
    queryFn: () => api.get<{ read_only: boolean; pulls: GithubOpenPull[] }>(`/repos/${repoId}/github-pulls`),
    enabled,
  });

export function useReviewPullNumber(repoId: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (number: number) => api.post<{ job: string }>(`/repos/${repoId}/pulls/review`, { number }),
    onSuccess: () => inv(["pulls"]),
  });
}

export const useChatThreads = (repoId: string, prId?: string | null) =>
  useQuery({
    queryKey: ["chat", repoId, prId ?? "repo"],
    queryFn: () => api.get<ChatThread[]>(`/repos/${repoId}/chat/threads`, prId ? { pr_id: prId } : undefined),
  });

/** One thread; polls while an answer is being written. */
export const useChatThread = (id: string | null) =>
  useQuery({
    queryKey: ["chat-thread", id ?? ""],
    queryFn: () => api.get<{ thread: ChatThread; messages: ChatMessage[] }>(`/chat/threads/${id}`),
    enabled: !!id,
    refetchInterval: (q) => (q.state.data?.messages.some((m) => m.status === "pending") ? 1500 : false),
  });

export function useAsk(repoId: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (b: { question: string; thread_id?: string | null; pr_id?: string | null }) =>
      api.post<{ thread_id: string; question_id: string; answer_id: string }>(`/repos/${repoId}/chat`, b),
    onSuccess: (r) => inv(["chat", repoId], ["chat-thread", r.thread_id]),
  });
}

export function useDeleteChatThread(repoId: string) {
  const inv = useInvalidate();
  return useMutation({ mutationFn: (id: string) => api.del(`/chat/threads/${id}`), onSuccess: () => inv(["chat", repoId]) });
}

export function useConnectRepo() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (b: ConnectRepoRequest) => api.post<Repository>("/repos", b),
    onSuccess: () => inv(qk.repos, qk.integrations, ["github", "repos"]),
  });
}
export function useDeleteRepo() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (id: string) => api.del<unknown>(`/repos/${enc(id)}`),
    onSuccess: () => inv(qk.repos),
  });
}
export function useResetLearning() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ id, scope }: { id: string; scope: LearningResetScope }) =>
      api.del<LearningResetResult>(`/repos/${enc(id)}/learning?scope=${scope}`),
    onSuccess: (_r, v) => inv(qk.repo(v.id), qk.rules(v.id), qk.rules()),
  });
}
export function useReindex() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ id, mode }: { id: string; mode?: "full" | "incremental" }) =>
      api.post<unknown>(`/repos/${enc(id)}/index`, mode ? { mode } : {}),
    onSuccess: (_d, v) => inv(qk.repos, qk.repo(v.id), qk.indexRuns(v.id), qk.jobs()),
  });
}
export function useUpdateRepoSettings(id: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (s: Partial<ReviewConfig>) => api.patch<Repository>(`/repos/${enc(id)}/settings`, s),
    onSuccess: () => inv(qk.repo(id), qk.repos),
  });
}
export const useIndexRuns = (id: string, live = false) =>
  useQuery({
    queryKey: qk.indexRuns(id),
    queryFn: () => api.list<IndexRun>(`/repos/${enc(id)}/index-runs`),
    enabled: !!id,
    refetchInterval: live ? 3000 : false,
  });
export const useTree = (id: string) =>
  useQuery({ queryKey: qk.tree(id), queryFn: () => api.list<TreeEntry>(`/repos/${enc(id)}/tree`), enabled: !!id });
export const useFile = (id: string, path: string | null, ref?: string) =>
  useQuery({
    queryKey: qk.file(id, path ?? "", ref),
    queryFn: () => api.get<FileContent>(`/repos/${enc(id)}/file`, { path, ref }),
    enabled: !!id && !!path,
    staleTime: 5 * 60_000,
  });
export const useSymbols = (id: string, q: string, path = "", enabled = true) =>
  useQuery({
    queryKey: qk.symbols(id, q, path),
    queryFn: () => api.list<Symbol>(`/repos/${enc(id)}/symbols`, { q, path }),
    enabled: !!id && enabled,
  });
export const useGraph = (id: string, target: { path?: string; symbol?: string }, depth: number) => {
  const key = target.symbol ? `s:${target.symbol}` : `p:${target.path ?? ""}`;
  return useQuery({
    queryKey: qk.graph(id, key, depth),
    queryFn: () => api.get<GraphResponse>(`/repos/${enc(id)}/graph`, { ...target, depth }),
    enabled: !!id && !!(target.path || target.symbol),
  });
};
export const useCodeSearch = (id: string, q: string) =>
  useQuery({
    queryKey: qk.search(id, q),
    queryFn: () => api.list<SearchHit>(`/repos/${enc(id)}/search`, { q }),
    enabled: !!id && q.trim().length > 1,
  });
export const useBranches = (id: string, enabled = true) =>
  useQuery({
    queryKey: qk.branches(id),
    queryFn: async () => {
      const raw = await api.list<Branch | string>(`/repos/${enc(id)}/branches`);
      return raw.map((b) => (typeof b === "string" ? { name: b } : b));
    },
    enabled: !!id && enabled,
  });
export function useCreateLocalPull(id: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (b: LocalPullRequest) => api.post<PullRequest>(`/repos/${enc(id)}/pulls/local`, b),
    onSuccess: () => inv(["pulls"]),
  });
}

// ───── knowledge ─────
export const useKnowledge = (id: string) =>
  useQuery({
    queryKey: qk.knowledge(id),
    queryFn: () => api.list<KnowledgeDoc>(`/repos/${enc(id)}/knowledge`),
    enabled: !!id,
  });
export const useKnowledgeDoc = (id: string, slug: string | null) =>
  useQuery({
    queryKey: qk.knowledgeDoc(id, slug ?? ""),
    queryFn: () => api.get<KnowledgeDoc>(`/repos/${enc(id)}/knowledge/${enc(slug ?? "")}`),
    enabled: !!id && !!slug,
  });
export function useSaveKnowledgeDoc(id: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ slug, title, content }: { slug: string; title?: string; content: string }) =>
      api.put<KnowledgeDoc>(`/repos/${enc(id)}/knowledge/${enc(slug)}`, { title, content }),
    onSuccess: (_d, v) => inv(qk.knowledge(id), qk.knowledgeDoc(id, v.slug)),
  });
}
export function useRebuildKnowledge(id: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: () => api.post<unknown>(`/repos/${enc(id)}/knowledge/rebuild`),
    onSuccess: () => inv(qk.knowledge(id), qk.jobs()),
  });
}

// ───── pulls / reviews ─────
export interface PullFilters {
  repo?: string;
  state?: string;
}
export const usePulls = (f: PullFilters) =>
  useQuery({ queryKey: qk.pulls(f), queryFn: () => api.list<PullRequest>("/pulls", { ...f }) });
export const usePull = (id: string) =>
  useQuery({ queryKey: qk.pull(id), queryFn: () => api.get<PullRequest>(`/pulls/${enc(id)}`), enabled: !!id });
export const useDiff = (id: string) =>
  useQuery({
    queryKey: qk.diff(id),
    queryFn: () => api.get<ChangeSet>(`/pulls/${enc(id)}/diff`),
    enabled: !!id,
    staleTime: 5 * 60_000,
  });
export const usePullReviews = (id: string) =>
  useQuery({
    queryKey: qk.pullReviews(id),
    queryFn: () => api.list<Review>(`/pulls/${enc(id)}/reviews`),
    enabled: !!id,
  });
export function useRunReview(prId: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: () => api.post<Review>(`/pulls/${enc(prId)}/reviews`),
    onSuccess: () => inv(qk.pullReviews(prId), qk.pull(prId), qk.jobs()),
  });
}
export const useReview = (id: string | null, live = false) =>
  useQuery({
    queryKey: qk.review(id ?? ""),
    queryFn: () => api.get<Review>(`/reviews/${enc(id ?? "")}`),
    enabled: !!id,
    // Poll while the review is queued/running (SSE is the primary channel; this is the fallback).
    refetchInterval: (q) => (live || ["queued", "running"].includes(q.state.data?.status ?? "") ? 4000 : false),
  });
export function useCancelReview() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (id: string) => api.post<unknown>(`/reviews/${enc(id)}/cancel`),
    onSuccess: (_d, id) => inv(qk.review(id), ["pull"]),
  });
}
export function usePostReview() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (id: string) => api.post<unknown>(`/reviews/${enc(id)}/post`),
    onSuccess: (_d, id) => inv(qk.review(id)),
  });
}
export const useTaskEvents = (reviewId: string, taskId: string | null, live = false) =>
  useQuery({
    queryKey: qk.taskEvents(reviewId, taskId ?? ""),
    queryFn: () => api.list<AgentEventRecord>(`/reviews/${enc(reviewId)}/tasks/${enc(taskId ?? "")}/events`),
    enabled: !!reviewId && !!taskId,
    refetchInterval: live ? 3000 : false,
  });
export const useTestRuns = (reviewId: string | null) =>
  useQuery({
    queryKey: qk.testRuns(reviewId ?? ""),
    queryFn: () => api.list<TestRun>(`/reviews/${enc(reviewId ?? "")}/test-runs`),
    enabled: !!reviewId,
  });

// ───── findings ─────
export interface FindingFilters {
  repo?: string;
  severity?: string;
  status?: string;
  category?: string;
  source?: string;
  q?: string;
}
export const useFindings = (f: FindingFilters, enabled = true) =>
  useQuery({ queryKey: qk.findings(f), queryFn: () => api.list<FindingListItem>("/findings", { ...f }), enabled });

/** Fix hand-off for one finding; fetched lazily (pass `enabled` when the Fix menu opens). */
export const useFindingFix = (id: string, enabled: boolean) =>
  useQuery({
    queryKey: qk.findingFix(id),
    queryFn: () => api.get<FindingFix>(`/findings/${enc(id)}/fix`),
    enabled: !!id && enabled,
    staleTime: 5 * 60_000,
  });

export function useUpdateFinding(reviewId?: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ id, status }: { id: string; status: FindingStatus }) =>
      api.patch<FindingRecord>(`/findings/${enc(id)}`, { status }),
    onSuccess: () => inv(["findings"], ...(reviewId ? [qk.review(reviewId)] : [])),
  });
}
export function useFindingFeedback(reviewId?: string) {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ id, kind, comment }: { id: string; kind: FeedbackKind; comment?: string }) =>
      api.post<unknown>(`/findings/${enc(id)}/feedback`, { kind, comment }),
    onSuccess: () => inv(...(reviewId ? [qk.review(reviewId)] : []), ["analytics"]),
  });
}

// ───── rules ─────
export const useRules = (repo?: string) =>
  useQuery({ queryKey: qk.rules(repo), queryFn: () => api.list<Rule>("/rules", { repo }) });
export function useCreateRule() {
  const inv = useInvalidate();
  return useMutation({ mutationFn: (r: RuleInput) => api.post<Rule>("/rules", r), onSuccess: () => inv(["rules"]) });
}
export function useUpdateRule() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: ({ id, ...patch }: Partial<RuleInput> & { id: string }) => api.patch<Rule>(`/rules/${enc(id)}`, patch),
    onSuccess: () => inv(["rules"]),
  });
}
export function useDeleteRule() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (id: string) => api.del<unknown>(`/rules/${enc(id)}`),
    onSuccess: () => inv(["rules"]),
  });
}

// ───── analytics ─────
export interface AnalyticsFilters {
  repo?: string;
  days: number;
}
export const useAnalyticsOverview = (f: AnalyticsFilters) =>
  useQuery({
    queryKey: qk.analytics(f),
    queryFn: () => api.get<AnalyticsOverview>("/analytics/overview", { ...f }),
  });
export const useTimeseries = (metric: TimeseriesMetric, f: AnalyticsFilters) =>
  useQuery({
    queryKey: qk.timeseries(metric, f),
    queryFn: () => api.get<Timeseries>("/analytics/timeseries", { metric, ...f }),
  });

// ───── integrations / settings / jobs ─────
export const useIntegrations = () =>
  useQuery({ queryKey: qk.integrations, queryFn: () => api.get<IntegrationsResponse>("/integrations") });
export const useSettings = () =>
  useQuery({ queryKey: qk.settings, queryFn: () => api.get<Partial<ReviewConfig>>("/settings") });
export function useUpdateSettings() {
  const inv = useInvalidate();
  return useMutation({
    mutationFn: (s: Partial<ReviewConfig>) => api.patch<Partial<ReviewConfig>>("/settings", s),
    onSuccess: () => inv(qk.settings),
  });
}
export const useAiSettings = () =>
  useQuery({ queryKey: qk.aiSettings, queryFn: () => api.get<AiSettings>("/settings/ai"), staleTime: 5 * 60_000 });
// Polled as well as refreshed on stream events: not every job kind (e.g. post_review)
// publishes a lifecycle event, so without polling a finished job could stay listed.
export const useJobs = (status?: string) =>
  useQuery({ queryKey: qk.jobs(status), queryFn: () => api.list<Job>("/jobs", { status }), refetchInterval: 10_000 });
export const useHealth = () =>
  useQuery({ queryKey: qk.health, queryFn: () => api.get<Health>("/health"), staleTime: 30_000 });
export const useTestRun = (id: string | null, enabled = true) =>
  useQuery({
    queryKey: ["test-run", id ?? ""],
    queryFn: () => api.get<TestRun>(`/test-runs/${enc(id ?? "")}`),
    enabled: !!id && enabled,
  });
