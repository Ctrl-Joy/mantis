//! Placeholder providers: the trait is the extension point. Every call fails
//! with `Integration("… not yet supported")` so callers surface a clear error.

use crate::*;
use mantis_core::MantisError;

macro_rules! stub_provider {
    ($ty:ident, $name:literal) => {
        #[derive(Debug, Clone, Default)]
        pub struct $ty;

        impl $ty {
            fn unsupported<T>() -> Result<T> {
                Err(MantisError::Integration(concat!($name, " is not yet supported").into()))
            }
        }

        #[async_trait]
        impl ScmProvider for $ty {
            fn name(&self) -> &'static str {
                $name
            }
            async fn get_pull_request(&self, _: &RepoRef, _: u64) -> Result<PrMetadata> {
                Self::unsupported()
            }
            async fn list_pr_files(&self, _: &RepoRef, _: u64) -> Result<Vec<PrFile>> {
                Self::unsupported()
            }
            async fn get_pr_diff(&self, _: &RepoRef, _: u64) -> Result<String> {
                Self::unsupported()
            }
            async fn post_review(&self, _: &RepoRef, _: u64, _: &ReviewPost) -> Result<PostedReview> {
                Self::unsupported()
            }
            async fn upsert_issue_comment(&self, _: &RepoRef, _: u64, _: Option<&str>, _: &str) -> Result<String> {
                Self::unsupported()
            }
            async fn find_issue_comment(&self, _: &RepoRef, _: u64, _: &str) -> Result<Option<String>> {
                Self::unsupported()
            }
            async fn upsert_check_run(&self, _: &RepoRef, _: &CheckRun) -> Result<String> {
                Self::unsupported()
            }
            async fn add_reaction(&self, _: &RepoRef, _: &ReactionTarget, _: &str) -> Result<()> {
                Self::unsupported()
            }
            async fn list_reactions(&self, _: &RepoRef, _: &ReactionTarget) -> Result<Vec<Reaction>> {
                Self::unsupported()
            }
            async fn list_installation_repos(&self) -> Result<Vec<InstallationRepo>> {
                Self::unsupported()
            }
        }
    };
}

stub_provider!(GitLabProvider, "gitlab");
stub_provider!(BitbucketProvider, "bitbucket");

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn stubs_fail_clearly() {
        let e = GitLabProvider.get_pull_request(&RepoRef::new("a", "b"), 1).await.unwrap_err();
        assert!(e.to_string().contains("gitlab is not yet supported"));
        assert_eq!(BitbucketProvider.name(), "bitbucket");
    }
}
