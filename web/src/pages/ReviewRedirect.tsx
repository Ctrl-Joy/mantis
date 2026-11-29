import { Navigate, useParams, useSearchParams } from "react-router-dom";
import { useReview } from "@/api/hooks";
import { ErrorState, Page, Spinner } from "@/components/ui";

/**
 * `/reviews/:id[?finding=<id>]`, the link MANTIS puts in GitHub comments and check runs.
 * Resolves the review's pull request and opens the PR workspace on that review; with
 * `finding`, the Files tab focuses the finding and opens its Fix menu.
 */
export function reviewTarget(review: { id: string; pr_id: string }, finding: string | null): string {
  const q = new URLSearchParams({ review: review.id });
  if (finding) {
    q.set("tab", "files");
    q.set("finding", finding);
    q.set("fix", "1");
  }
  return `/pulls/${encodeURIComponent(review.pr_id)}?${q.toString()}`;
}

export function ReviewRedirect() {
  const { id = "" } = useParams();
  const [params] = useSearchParams();
  const review = useReview(id);
  if (review.error)
    return (
      <Page>
        <ErrorState error={review.error} title="Could not open this review" onRetry={() => review.refetch()} />
      </Page>
    );
  if (!review.data)
    return (
      <div className="flex h-full items-center justify-center gap-2 text-sm text-fg-muted">
        <Spinner />
        Opening review…
      </div>
    );
  return <Navigate to={reviewTarget(review.data, params.get("finding"))} replace />;
}
