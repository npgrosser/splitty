//! What a branch is compared with.
//!
//! Without a name that is the main branch which the branch left last, so that
//! the comparison holds the fewest commits. A local one that is behind the one
//! of `origin`, or ahead of it, would otherwise add commits of others.
use super::repository::{branch_of, Branch, Repository};
use super::Error;
use splitty_core::mux::diff::{
    branch_name_is_valid, commit_id_is_valid, Since, Standing, LAST_COMMIT,
};
use std::collections::HashMap;

/// Where a comparison begins.
pub(super) struct Start {
    /// The ID of a commit, or of the tree without files before the first one.
    pub(super) commit: String,
    pub(super) standing: Standing,
}

/// A branch as HEAD left it.
struct Distance<'a> {
    branch: &'a Branch,
    ahead: u32,
    behind: u32,
}

impl Repository {
    /// Where the branch left the one that `base` names, or without a name the
    /// nearest main branch. On a main branch itself, and where there is none,
    /// that is the last commit.
    pub(super) async fn start_at(&self, base: Option<&str>) -> Result<Start, Error> {
        let head = self.layout.head()?;
        let own = branch_of(&head).map(Branch::local);
        let groups = self.layout.main_branches();
        let named = base.filter(|name| *name != LAST_COMMIT).map(Branch::named);
        let wanted = (groups.iter().flatten())
            .chain(named.iter().flatten())
            .chain(&own);
        let commits = self.commits(wanted).await?;
        let exists = |branch: &&Branch| commits.contains_key(&branch.full);

        let empty = Vec::new();
        let main = (groups.iter())
            .find(|group| group.iter().any(|branch| exists(&branch)))
            .unwrap_or(&empty);
        let main: Vec<&Branch> = main.iter().filter(exists).collect();
        let head = match &own {
            Some(own) => commits.get(&own.full).cloned(),
            None => Some(head.trim_end().to_owned()).filter(|id| commit_id_is_valid(id)),
        };
        let is_own = |branch: &Branch| Some(branch) == own.as_ref();
        let other = match &named {
            Some(named) => {
                let found = named.iter().find(exists).ok_or(Error::Unknown)?;
                let head = head.as_deref().ok_or(Error::Unrelated)?;
                Some(self.distance(found, &commits[&found.full], head).await?)
            }
            None if base.is_some() || main.iter().any(|branch| is_own(branch)) => None,
            None => {
                let mut nearest: Option<Distance> = None;
                for branch in &main {
                    let Some(head) = &head else {
                        break;
                    };
                    let next = self.distance(branch, &commits[&branch.full], head).await?;
                    if nearest.as_ref().is_none_or(|last| next.ahead < last.ahead) {
                        nearest = Some(next);
                    }
                }
                nearest
            }
        };
        let since = match &other {
            None => None,
            Some(other) => {
                let head = head.as_deref().unwrap_or_default();
                let commit = self
                    .ask(&["merge-base", &commits[&other.branch.full], head])
                    .await?
                    .filter(|id| commit_id_is_valid(id))
                    .ok_or(Error::Unrelated)?;
                Some(Since {
                    name: other.branch.name.clone(),
                    commit,
                    ahead: other.ahead,
                    behind: other.behind,
                })
            }
        };
        let commit = match (&since, head) {
            (Some(since), _) => since.commit.clone(),
            (None, Some(head)) => head,
            (None, None) => self.nothing().to_owned(),
        };
        let is_other = |branch: &&&Branch| {
            !is_own(branch) && other.as_ref().is_none_or(|other| other.branch != **branch)
        };
        Ok(Start {
            commit,
            standing: Standing {
                branch: own
                    .as_ref()
                    .map(|own| own.name.clone())
                    .filter(|name| branch_name_is_valid(name)),
                since,
                others: (main.iter().filter(is_other))
                    .map(|branch| branch.name.clone())
                    .collect(),
            },
        })
    }

    /// The commits of those of `branches` that exist, by their full names.
    async fn commits<'a>(
        &self,
        branches: impl Iterator<Item = &'a Branch>,
    ) -> Result<HashMap<String, String>, Error> {
        let mut args = vec!["for-each-ref", "--format=%(objectname) %(refname)"];
        args.extend(branches.map(|branch| branch.full.as_str()));
        let wanted: std::collections::HashSet<_> = args.iter().skip(2).copied().collect();
        let list = self.run(&args, super::OUTPUT_BYTES).await?;
        // A name also finds what is below it.
        Ok(String::from_utf8_lossy(&list)
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(id, name)| wanted.contains(name) && commit_id_is_valid(id))
            .map(|(id, name)| (name.to_owned(), id.to_owned()))
            .collect())
    }

    async fn distance<'a>(
        &self,
        branch: &'a Branch,
        commit: &str,
        head: &str,
    ) -> Result<Distance<'a>, Error> {
        let between = format!("{commit}...{head}");
        let counts = self
            .ask(&["rev-list", "--count", "--left-right", &between])
            .await?
            .ok_or(Error::Git)?;
        let (behind, ahead) = counts.split_once('\t').ok_or(Error::Git)?;
        Ok(Distance {
            branch,
            ahead: ahead.parse().map_err(|_| Error::Git)?,
            behind: behind.parse().map_err(|_| Error::Git)?,
        })
    }
}
