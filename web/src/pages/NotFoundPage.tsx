import { EmptyState, ButtonLink } from "@/components/ui";

export function NotFoundPage() {
  return <EmptyState className="mt-16" title="Page not found" description="The page you are looking for does not exist." action={<ButtonLink to="/">Go to overview</ButtonLink>} />;
}
