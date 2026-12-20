//! The in-memory host's code host port.

use async_trait::async_trait;
use plow_ports::code_host::*;
use plow_ports::manifest::{CapabilitiesManifest, MarkupList, PermissionMapping, WriteOperation};
use plow_ports::*;
use serde_json::json;
use std::collections::BTreeMap;

use crate::{MarkerFact, MemHost, PullRequestFacts, ADAPTER};

fn down(what: &str) -> PortError {
    PortError::Unavailable(format!("the in-memory code host is down ({what})"))
}

fn mine(r: &HostRef) -> PortResult<&str> {
    if r.adapter == ADAPTER {
        Ok(&r.id)
    } else {
        Err(PortError::Refused(format!(
            "not a reference of this adapter: {}",
            r.render()
        )))
    }
}

fn target_key(t: &WriteTarget) -> String {
    match t {
        WriteTarget::PullRequest { pull_request } => {
            format!("{}#pr:{}", pull_request.repository.id, pull_request.number)
        }
        WriteTarget::Issue { issue } => format!("issue:{}", issue.id),
    }
}

/// The active markup the in-memory host finds in text it stores, by the kinds its markup list
/// names: the commands it runs (`/approve`, `/merge`, anywhere a word starts), mentions,
/// issue-closing keywords, suggestion blocks, commit trailers, title prefixes that change a
/// pull request's state and strings that make its CI skip a run. Text in a code span or a fenced
/// block is inert, and so is a token a sanitizer broke, for example with a zero-width joiner. A
/// test asks this, not for one way of cleaning, whether the host would act on stored text.
pub fn active_markup(text: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static PATTERNS: OnceLock<Vec<regex::Regex>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            r"(?:^|[\s,;:(\[])(/(?:approve|merge))\b",
            r"(?:^|[^\w@])(@[A-Za-z0-9][A-Za-z0-9-]*)",
            r"(?i)\b((?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s+(?:[\w.-]+/[\w.-]+)?#\d+)",
            r"(?i)^\s*((?:signed-off-by|co-authored-by|reviewed-by):)",
            r"^\s*(Draft:|WIP:|\[WIP\])",
            r"(?i)(\[(?:skip ci|ci skip|no ci|skip actions)\])",
        ]
        .iter()
        .map(|p| regex::Regex::new(p).expect("a valid pattern"))
        .collect()
    });
    let mut found = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let l = line.trim_start();
        if l.starts_with("```") {
            if !fenced && l.starts_with("```suggestion") {
                found.push("```suggestion".to_string());
            }
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // A code span shows its text and runs none of it.
        let mut plain = String::with_capacity(line.len());
        let mut in_code = false;
        for ch in line.chars() {
            if ch == '`' {
                in_code = !in_code;
                plain.push(' ');
            } else {
                plain.push(if in_code { ' ' } else { ch });
            }
        }
        for re in patterns {
            for c in re.captures_iter(&plain) {
                if let Some(m) = c.get(1) {
                    found.push(m.as_str().to_string());
                }
            }
        }
    }
    found
}

/// What a host does with text it stores: it runs each `/approve` and `/merge` that
/// [`active_markup`] finds, as the text's author. The fake does this so that a test can see a
/// command the sanitizer left active take effect.
pub fn run_text_commands(
    s: &mut crate::HostState,
    repo: &str,
    number: &str,
    text: &str,
    author: &str,
) {
    let key = (repo.to_string(), number.to_string());
    for m in active_markup(text) {
        if m == "/approve" {
            if let Some(p) = s.pull_requests.get_mut(&key) {
                let head = p.head.clone();
                p.approvals.push((author.into(), Some(head)));
            }
        } else if m == "/merge" {
            if let Some(p) = s.pull_requests.get_mut(&key) {
                p.state = PullRequestState::Merged;
                p.merged_by = Some(author.into());
                p.merged_head = Some(p.head.clone());
            }
        }
    }
}

/// Neutralizes every item of the list: each piece of active markup gets a zero-width joiner
/// after its first character, so that the host renders the text and runs nothing.
pub fn neutralize(list: &MarkupList, text: &str) -> String {
    let mut out = text.to_string();
    let mut needles: Vec<String> = list.items.iter().map(|i| i.example.clone()).collect();
    // The general forms each category stands for, beyond the examples.
    needles.extend(
        [
            "/",
            "@",
            "```suggestion",
            "Closes",
            "closes",
            "Fixes",
            "fixes",
            "Resolves",
            "Signed-off-by:",
            "Draft:",
            "WIP:",
            "[skip ci]",
            "[ci skip]",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    for n in needles {
        let mut chars = n.chars();
        let Some(first) = chars.next() else { continue };
        let rest: String = chars.collect();
        out = out.replace(&n, &format!("{first}\u{200d}{rest}"));
    }
    out
}

#[async_trait]
impl CodeHostPort for MemHost {
    fn manifest(&self) -> CapabilitiesManifest {
        self.with(|s| s.manifest_code_host.clone())
    }
    fn permission_mapping(&self) -> Option<PermissionMapping> {
        self.with(|s| s.permission_mapping.clone())
    }
    fn markup_list(&self) -> Option<MarkupList> {
        self.with(|s| s.markup_list.clone())
    }
    fn write_surface(&self) -> Option<Vec<WriteOperation>> {
        self.with(|s| s.write_surface.clone())
    }
    fn sanitize(&self, text: &str) -> Option<String> {
        self.with(|s| s.markup_list.clone())
            .map(|l| neutralize(&l, text))
    }

    async fn resolve_repository(&self, repository: &RepoRef) -> PortResult<ResolvedRepository> {
        self.record(
            "code_host",
            "resolveRepository",
            json!({"repository": repository.render()}),
        );
        let id = mine(repository)?;
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("resolveRepository"));
            }
            let r = s
                .repos
                .get(id)
                .ok_or_else(|| PortError::Refused(format!("no repository {id}")))?;
            Ok(ResolvedRepository {
                repository: MemHost::r(&r.id),
                namespaces: r.namespaces.iter().map(|n| MemHost::r(n)).collect(),
                default_branch: r.default_branch.clone(),
            })
        })
    }

    async fn protected_head(&self, query: &ProtectedHeadQuery) -> PortResult<ProtectedHeadAnswer> {
        self.record(
            "code_host",
            "protectedHead",
            serde_json::to_value(query).unwrap_or_default(),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("protectedHead"));
            }
            match query {
                ProtectedHeadQuery::Branch {
                    repository,
                    branch,
                    commit,
                } => {
                    let r = s
                        .repos
                        .get(mine(repository)?)
                        .ok_or_else(|| down("no repo"))?;
                    let Some(b) = r.branches.get(branch) else {
                        return Ok(ProtectedHeadAnswer {
                            protected: false,
                            commit_on_branch: commit.as_ref().map(|_| false),
                            head: None,
                            reason: Some(format!("no branch {branch}")),
                        });
                    };
                    let protected = b.protection.protected && !b.protection.unreadable;
                    Ok(ProtectedHeadAnswer {
                        protected,
                        commit_on_branch: commit.as_ref().map(|c| b.commits.contains(c)),
                        head: Some(b.head.clone()),
                        reason: if protected {
                            None
                        } else if b.protection.unreadable {
                            Some("the rule's exceptions cannot be read".into())
                        } else {
                            b.protection
                                .reason
                                .clone()
                                .or(Some("no protection rule".into()))
                        },
                    })
                }
                ProtectedHeadQuery::DefaultHead { repository } => {
                    let r = s
                        .repos
                        .get(mine(repository)?)
                        .ok_or_else(|| down("no repo"))?;
                    let b = r
                        .branches
                        .get(&r.default_branch)
                        .ok_or_else(|| down("no default"))?;
                    let protected = b.protection.protected && !b.protection.unreadable;
                    Ok(ProtectedHeadAnswer {
                        protected,
                        commit_on_branch: None,
                        head: Some(b.head.clone()),
                        reason: if protected {
                            None
                        } else {
                            b.protection.reason.clone()
                        },
                    })
                }
                ProtectedHeadQuery::Tag { repository, tag } => {
                    let r = s
                        .repos
                        .get(mine(repository)?)
                        .ok_or_else(|| down("no repo"))?;
                    let t = r.tags.get(tag);
                    Ok(ProtectedHeadAnswer {
                        protected: t.map(|t| t.protected).unwrap_or(false),
                        commit_on_branch: None,
                        head: t.map(|t| t.commit.clone()),
                        reason: None,
                    })
                }
            }
        })
    }

    async fn read_files(
        &self,
        repository: &RepoRef,
        commit: &Sha,
        paths: &[String],
    ) -> PortResult<BTreeMap<String, Option<String>>> {
        self.record(
            "code_host",
            "readFiles",
            json!({"repository": repository.render(), "commit": commit, "paths": paths}),
        );
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readFiles"));
            }
            let r = s.repos.get(&id).ok_or_else(|| down("no repo"))?;
            let tree = r
                .files
                .get(commit)
                .ok_or_else(|| PortError::Refused(format!("no commit {commit}")))?;
            if paths.is_empty() {
                return Ok(tree
                    .iter()
                    .map(|(k, v)| (k.clone(), Some(v.clone())))
                    .collect());
            }
            Ok(paths
                .iter()
                .map(|p| {
                    if let Some(prefix) = p.strip_suffix('/') {
                        let hits: Vec<_> = tree.keys().filter(|k| k.starts_with(prefix)).collect();
                        (
                            p.clone(),
                            if hits.is_empty() {
                                None
                            } else {
                                Some(
                                    hits.iter()
                                        .map(|h| h.to_string())
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                )
                            },
                        )
                    } else {
                        (p.clone(), tree.get(p).cloned())
                    }
                })
                .collect())
        })
    }

    async fn read_branch_head(
        &self,
        repository: &RepoRef,
        branch: &str,
    ) -> PortResult<Option<Sha>> {
        self.record(
            "code_host",
            "readBranchHead",
            json!({"repository": repository.render(), "branch": branch}),
        );
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readBranchHead"));
            }
            Ok(s.repos
                .get(&id)
                .and_then(|r| r.branches.get(branch))
                .map(|b| b.head.clone()))
        })
    }

    async fn push(&self, request: &PushRequest) -> PortResult<Sha> {
        let id = mine(&request.repository)?.to_string();
        let args = serde_json::to_value(request).unwrap_or_default();
        // The port pushes no agent branch whose runs the repository's CI would show a machine
        // token, and what the adapter cannot tell counts as shown (PLOW-PORT-CODE-HOST). The
        // refusal has its own name in the log: nothing was pushed.
        let exposed = self.with(|s| {
            s.repos
                .get(&id)
                .is_some_and(|r| r.machine_token_exposed != Some(false))
        });
        if exposed {
            self.record("code_host", "pushRefused", args);
            return Err(PortError::Refused(format!(
                "the CI of {id} would expose a machine token to a run of {}, or cannot tell",
                request.branch
            )));
        }
        self.record("code_host", "push", args);
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("push"));
            }
            let sha = s.fresh_id("c");
            let base_files = s
                .repos
                .get(&id)
                .and_then(|r| r.files.get(&request.base).cloned())
                .unwrap_or_default();
            // The default branch is protected: nobody pushes to it, the bot-applier included.
            let protected = s
                .repos
                .get(&id)
                .map(|r| r.default_branch == request.branch)
                .unwrap_or(false);
            if protected {
                return Err(PortError::Refused(format!(
                    "{} is protected",
                    request.branch
                )));
            }
            // A patch that does not apply is refused before the branch moves.
            let Some(files) = crate::patch::apply(&base_files, &request.patch) else {
                return Err(PortError::Refused(
                    "the patch does not apply at its base".into(),
                ));
            };
            let r = s.repos.get_mut(&id).ok_or_else(|| down("no repo"))?;
            let b = r.branches.entry(request.branch.clone()).or_default();
            b.head = sha.clone();
            b.commits.insert(request.base.clone());
            b.commits.insert(sha.clone());
            r.files.insert(sha.clone(), files);
            if std::mem::take(&mut s.faults.lose_next_push_answer) {
                return Err(PortError::Unavailable("the push timed out".into()));
            }
            Ok(sha)
        })
    }

    async fn open_or_update_pull_request(
        &self,
        draft: &PullRequestDraft,
    ) -> PortResult<PullRequestRef> {
        self.record(
            "code_host",
            "openOrUpdatePullRequest",
            serde_json::to_value(draft).unwrap_or_default(),
        );
        let id = mine(&draft.repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("openOrUpdatePullRequest"));
            }
            let bot = s.bot_account.clone();
            let existing = s
                .pull_requests
                .values()
                .find(|p| {
                    p.repo == id
                        && p.head_branch == draft.head_branch
                        && p.state == PullRequestState::Open
                })
                .map(|p| p.number.clone());
            let r = s.repos.get_mut(&id).ok_or_else(|| down("no repo"))?;
            let head = r
                .branches
                .get(&draft.head_branch)
                .map(|b| b.head.clone())
                .unwrap_or_default();
            let base = r
                .branches
                .get(&draft.base_branch)
                .map(|b| b.head.clone())
                .unwrap_or_default();
            let number = match existing {
                Some(n) => n,
                None => {
                    let n = r.next_pr.to_string();
                    r.next_pr += 1;
                    n
                }
            };
            let pr = s
                .pull_requests
                .entry((id.clone(), number.clone()))
                .or_insert_with(|| PullRequestFacts {
                    repo: id.clone(),
                    number: number.clone(),
                    head: head.clone(),
                    base: base.clone(),
                    base_branch: draft.base_branch.clone(),
                    head_branch: draft.head_branch.clone(),
                    head_repo: id.clone(),
                    state: PullRequestState::Open,
                    draft: true,
                    author: bot.clone(),
                    pushers: Some(vec![bot.clone()]),
                    approvals: vec![],
                    body: String::new(),
                    title: String::new(),
                    merged_by: None,
                    merged_head: None,
                    base_head_before: None,
                    threads: vec![],
                    markers: vec![],
                    statuses: vec![],
                    checks_state: "pending".into(),
                    check_runs: vec![],
                    reverts: None,
                });
            pr.head = head;
            pr.title = draft.title.clone();
            pr.body = draft.body.clone();
            run_text_commands(s, &id, &number, &draft.body, &bot);
            Ok(PullRequestRef {
                repository: MemHost::r(&id),
                number,
            })
        })
    }

    async fn mark_ready(&self, pull_request: &PullRequestRef) -> PortResult<()> {
        self.record(
            "code_host",
            "markReady",
            json!({"pullRequest": pull_request}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("markReady"));
            }
            let pr = s
                .pull_requests
                .get_mut(&(
                    pull_request.repository.id.clone(),
                    pull_request.number.clone(),
                ))
                .ok_or_else(|| PortError::Refused("no pull request".into()))?;
            pr.draft = false;
            Ok(())
        })
    }

    async fn read_pull_request(&self, pull_request: &PullRequestRef) -> PortResult<PullRequest> {
        self.record(
            "code_host",
            "readPullRequest",
            json!({"pullRequest": pull_request}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readPullRequest"));
            }
            let p = s
                .pull_requests
                .get(&(
                    pull_request.repository.id.clone(),
                    pull_request.number.clone(),
                ))
                .ok_or_else(|| PortError::Refused("no pull request".into()))?;
            Ok(PullRequest {
                reference: pull_request.clone(),
                head: p.head.clone(),
                base: p.base.clone(),
                base_branch: p.base_branch.clone(),
                head_branch: p.head_branch.clone(),
                head_repository: MemHost::r(&p.head_repo),
                state: p.state,
                draft: p.draft,
                author: MemHost::r(&p.author),
                pushers: p
                    .pushers
                    .as_ref()
                    .map(|v| v.iter().map(|a| MemHost::r(a)).collect()),
                approvals: p
                    .approvals
                    .iter()
                    .map(|(a, h)| Approval {
                        approver: MemHost::r(a),
                        at_head: h.clone(),
                    })
                    .collect(),
            })
        })
    }

    async fn merge_at_head(
        &self,
        pull_request: &PullRequestRef,
        expected_head: &Sha,
    ) -> PortResult<MergeOutcome> {
        self.record(
            "code_host",
            "mergeAtHead",
            json!({"pullRequest": pull_request, "expectedHead": expected_head}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("mergeAtHead"));
            }
            let bot = s.bot_account.clone();
            let key = (
                pull_request.repository.id.clone(),
                pull_request.number.clone(),
            );
            let Some(p) = s.pull_requests.get(&key).cloned() else {
                return Err(PortError::Refused("no pull request".into()));
            };
            if s.faults.push_before_merge {
                let sha = s.fresh_id("c");
                s.commit(&p.repo, &p.head_branch, &sha, &[("src/late.rs", "late")]);
                if let Some(pr) = s.pull_requests.get_mut(&key) {
                    pr.head = sha;
                    pr.pushers
                        .get_or_insert_with(Vec::new)
                        .push("u-late".into());
                }
                return Ok(MergeOutcome::HeadMoved);
            }
            if &p.head != expected_head {
                return Ok(MergeOutcome::HeadMoved);
            }
            let merge_commit = s.fresh_id("m");
            let base_before = s
                .repos
                .get(&p.repo)
                .and_then(|r| r.branches.get(&p.base_branch))
                .map(|b| b.head.clone())
                .unwrap_or_default();
            if let Some(pr) = s.pull_requests.get_mut(&key) {
                pr.state = PullRequestState::Merged;
                pr.merged_by = Some(bot);
                pr.merged_head = Some(p.head.clone());
                pr.base_head_before = Some(base_before);
            }
            s.commit(&p.repo, &p.base_branch, &merge_commit, &[]);
            Ok(MergeOutcome::Merged { merge_commit })
        })
    }

    async fn read_merge_record(&self, pull_request: &PullRequestRef) -> PortResult<MergeRecord> {
        self.record(
            "code_host",
            "readMergeRecord",
            json!({"pullRequest": pull_request}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readMergeRecord"));
            }
            let p = s
                .pull_requests
                .get(&(
                    pull_request.repository.id.clone(),
                    pull_request.number.clone(),
                ))
                .ok_or_else(|| PortError::Refused("no pull request".into()))?;
            if p.state != PullRequestState::Merged {
                return Err(PortError::Refused("not merged".into()));
            }
            Ok(MergeRecord {
                pull_request: pull_request.clone(),
                merged_by: MemHost::r(p.merged_by.as_deref().unwrap_or("")),
                merged_head: p.merged_head.clone().unwrap_or_default(),
                base_branch: p.base_branch.clone(),
                base_head_before: p.base_head_before.clone().unwrap_or_default(),
                approvals: p
                    .approvals
                    .iter()
                    .map(|(a, h)| Approval {
                        approver: MemHost::r(a),
                        at_head: h.clone(),
                    })
                    .collect(),
                threads: p.threads.iter().map(|t| MemHost::r(t)).collect(),
            })
        })
    }

    async fn read_approval_policy(&self, repository: &RepoRef) -> PortResult<ApprovalPolicy> {
        self.record(
            "code_host",
            "readApprovalPolicy",
            json!({"repository": repository.render()}),
        );
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readApprovalPolicy"));
            }
            s.repos
                .get(&id)
                .and_then(|r| r.approval_policy.clone())
                .ok_or_else(|| PortError::Unavailable("the approval policy cannot be read".into()))
        })
    }

    async fn post_comment(&self, target: &WriteTarget, text: &str) -> PortResult<CommentRef> {
        self.record(
            "code_host",
            "postComment",
            json!({"target": target, "text": text}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("postComment"));
            }
            let id = s.fresh_id("cm");
            let bot = s.bot_account.clone();
            let (repo, on) = match target {
                WriteTarget::PullRequest { pull_request } => (
                    pull_request.repository.id.clone(),
                    format!("pr:{}", pull_request.number),
                ),
                WriteTarget::Issue { issue } => (String::new(), format!("issue:{}", issue.id)),
            };
            let seq = s.next_id;
            if let Some(number) = on.strip_prefix("pr:") {
                run_text_commands(s, &repo, number, text, &bot);
            }
            s.comments.insert(
                id.clone(),
                crate::CommentFact {
                    id: id.clone(),
                    repo,
                    on,
                    author: bot,
                    body: text.into(),
                    kind: CommentKind::PullRequest,
                    edited: false,
                    seq,
                },
            );
            Ok(MemHost::r(&id))
        })
    }

    async fn post_thread(
        &self,
        pull_request: &PullRequestRef,
        path: &str,
        text: &str,
    ) -> PortResult<ThreadRef> {
        self.record(
            "code_host",
            "postThread",
            json!({"pullRequest": pull_request, "path": path, "text": text}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("postThread"));
            }
            let id = s.fresh_id("th");
            s.threads.insert(
                id.clone(),
                crate::ThreadFact {
                    id: id.clone(),
                    resolved: false,
                    resolved_by: None,
                    text_unchanged: true,
                    body: text.into(),
                },
            );
            if let Some(p) = s.pull_requests.get_mut(&(
                pull_request.repository.id.clone(),
                pull_request.number.clone(),
            )) {
                p.threads.push(id.clone());
            }
            Ok(MemHost::r(&id))
        })
    }

    async fn read_comment(&self, comment: &CommentRef) -> PortResult<Comment> {
        self.record(
            "code_host",
            "readComment",
            json!({"comment": comment.render()}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readComment"));
            }
            let c = s
                .comments
                .get(&comment.id)
                .ok_or_else(|| PortError::Refused("no comment".into()))?;
            Ok(Comment {
                reference: comment.clone(),
                author: MemHost::r(&c.author),
                body: c.body.clone(),
                kind: c.kind,
                edited: c.edited,
            })
        })
    }

    async fn list_comments_since(
        &self,
        repository: &RepoRef,
        since: Option<&str>,
    ) -> PortResult<Vec<Comment>> {
        self.record(
            "code_host",
            "listCommentsSince",
            json!({"repository": repository.render(), "since": since}),
        );
        let id = mine(repository)?.to_string();
        let since: u64 = since.and_then(|s| s.parse().ok()).unwrap_or(0);
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("listCommentsSince"));
            }
            let mut v: Vec<_> = s
                .comments
                .values()
                .filter(|c| c.repo == id && c.seq > since)
                .collect();
            v.sort_by_key(|c| c.seq);
            Ok(v.into_iter()
                .map(|c| Comment {
                    reference: MemHost::r(&c.id),
                    author: MemHost::r(&c.author),
                    body: c.body.clone(),
                    kind: c.kind,
                    edited: c.edited,
                })
                .collect())
        })
    }

    async fn read_thread(&self, thread: &ThreadRef) -> PortResult<Thread> {
        self.record(
            "code_host",
            "readThread",
            json!({"thread": thread.render()}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readThread"));
            }
            let t = s
                .threads
                .get(&thread.id)
                .ok_or_else(|| PortError::Refused("no thread".into()))?;
            let names_resolver = s
                .manifest_code_host
                .has(plow_protocol::Capability::ThreadResolver);
            Ok(Thread {
                reference: thread.clone(),
                resolved: t.resolved,
                resolved_by: if names_resolver {
                    t.resolved_by.as_ref().map(|a| MemHost::r(a))
                } else {
                    None
                },
                text_unchanged: t.text_unchanged,
            })
        })
    }

    async fn set_marker(&self, target: &WriteTarget, marker: &str) -> PortResult<()> {
        self.record(
            "code_host",
            "setMarker",
            json!({"target": target, "marker": marker}),
        );
        self.mark(target, marker, true)
    }

    async fn clear_marker(&self, target: &WriteTarget, marker: &str) -> PortResult<()> {
        self.record(
            "code_host",
            "clearMarker",
            json!({"target": target, "marker": marker}),
        );
        self.mark(target, marker, false)
    }

    async fn read_marker_events(&self, target: &WriteTarget) -> PortResult<Vec<MarkerEvent>> {
        self.record("code_host", "readMarkerEvents", json!({"target": target}));
        let key = target_key(target);
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readMarkerEvents"));
            }
            let history = s
                .manifest_code_host
                .has(plow_protocol::Capability::LabelHistory);
            let events = s
                .pull_requests
                .values()
                .find(|p| format!("{}#pr:{}", p.repo, p.number) == key)
                .map(|p| p.markers.clone())
                .unwrap_or_default();
            Ok(events
                .into_iter()
                .map(|m| MarkerEvent {
                    marker: m.marker,
                    set: m.set,
                    actor: if history {
                        m.actor.map(|a| MemHost::r(&a))
                    } else {
                        None
                    },
                    at: m.at,
                })
                .collect())
        })
    }

    async fn set_status(&self, repository: &RepoRef, commit: &Sha, state: &str) -> PortResult<()> {
        self.record(
            "code_host",
            "setStatus",
            json!({"repository": repository.render(), "commit": commit, "state": state}),
        );
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("setStatus"));
            }
            for p in s
                .pull_requests
                .values_mut()
                .filter(|p| p.repo == id && &p.head == commit)
            {
                p.statuses.push(("plow".into(), state.into()));
            }
            Ok(())
        })
    }

    async fn read_head_checks(&self, pull_request: &PullRequestRef) -> PortResult<HeadChecks> {
        self.record(
            "code_host",
            "readHeadChecks",
            json!({"pullRequest": pull_request}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readHeadChecks"));
            }
            let p = s
                .pull_requests
                .get(&(
                    pull_request.repository.id.clone(),
                    pull_request.number.clone(),
                ))
                .ok_or_else(|| PortError::Refused("no pull request".into()))?;
            Ok(HeadChecks {
                state: p.checks_state.clone(),
                entries: p
                    .check_runs
                    .iter()
                    .map(|r| HeadCheckEntry {
                        name: "ci".into(),
                        state: p.checks_state.clone(),
                        ci_run: Some(MemHost::r(r)),
                    })
                    .collect(),
            })
        })
    }

    async fn read_actor(&self, actor: &ActorRef) -> PortResult<Actor> {
        self.record("code_host", "readActor", json!({"actor": actor.render()}));
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readActor"));
            }
            // A kind the host does not report is a bot (PLOW-PORT-CODE-HOST).
            let kind = s
                .actors
                .get(&actor.id)
                .cloned()
                .flatten()
                .unwrap_or(ActorKind::Bot);
            Ok(Actor {
                reference: actor.clone(),
                kind,
            })
        })
    }

    async fn who_am_i(&self) -> PortResult<Actor> {
        self.record("code_host", "whoAmI", json!({}));
        let bot = self.with(|s| s.bot_account.clone());
        Ok(Actor {
            reference: MemHost::r(&bot),
            kind: ActorKind::Bot,
        })
    }

    async fn read_permission(
        &self,
        repository: &RepoRef,
        actor: &ActorRef,
        protected_branch: Option<&str>,
        purpose: PermissionPurpose,
    ) -> PortResult<PermissionAnswer> {
        self.record("code_host", "readPermission", json!({"repository": repository.render(), "actor": actor.render(), "branch": protected_branch, "purpose": purpose}));
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("readPermission"));
            }
            let level = match s.effective_permission(&id, &actor.id) {
                Some(l) => l,
                None if s.faults.guess_write_for_unreadable_permission => PermissionLevel::Write,
                None => match purpose {
                    PermissionPurpose::Grant => PermissionLevel::None,
                    PermissionPurpose::Cap => PermissionLevel::Admin,
                },
            };
            let may_merge = protected_branch.map(|_| {
                s.may_merge
                    .get(&(id.clone(), actor.id.clone()))
                    .copied()
                    .unwrap_or(false)
            });
            Ok(PermissionAnswer { level, may_merge })
        })
    }

    async fn open_revert_pull_request(
        &self,
        pull_request: &PullRequestRef,
    ) -> PortResult<PullRequestRef> {
        self.record(
            "code_host",
            "openRevertPullRequest",
            json!({"pullRequest": pull_request}),
        );
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("openRevertPullRequest"));
            }
            let bot = s.bot_account.clone();
            let repo_id = pull_request.repository.id.clone();
            let r = s.repos.get_mut(&repo_id).ok_or_else(|| down("no repo"))?;
            let number = r.next_pr.to_string();
            r.next_pr += 1;
            let head = r
                .branches
                .get(&r.default_branch)
                .map(|b| b.head.clone())
                .unwrap_or_default();
            s.pull_requests.insert(
                (repo_id.clone(), number.clone()),
                PullRequestFacts {
                    repo: repo_id.clone(),
                    number: number.clone(),
                    head: head.clone(),
                    base: head,
                    base_branch: "main".into(),
                    head_branch: format!("revert-{}", pull_request.number),
                    head_repo: repo_id.clone(),
                    state: PullRequestState::Open,
                    draft: false,
                    author: bot.clone(),
                    pushers: Some(vec![bot]),
                    approvals: vec![],
                    body: format!("Reverts #{}", pull_request.number),
                    title: format!("Revert #{}", pull_request.number),
                    merged_by: None,
                    merged_head: None,
                    base_head_before: None,
                    threads: vec![],
                    markers: vec![],
                    statuses: vec![],
                    checks_state: "pending".into(),
                    check_runs: vec![],
                    reverts: Some(pull_request.number.clone()),
                },
            );
            Ok(PullRequestRef {
                repository: MemHost::r(&repo_id),
                number,
            })
        })
    }

    async fn bot_posture(&self, repository: &RepoRef) -> PortResult<BotPosture> {
        self.record(
            "code_host",
            "botPosture",
            json!({"repository": repository.render()}),
        );
        let id = mine(repository)?.to_string();
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("botPosture"));
            }
            // A posture the host does not show is answered as one that forbids plow's work.
            Ok(s.repos
                .get(&id)
                .and_then(|r| r.bot_posture.clone())
                .unwrap_or(BotPosture {
                    permission: PermissionLevel::Admin,
                    approval_counts_on_own_pull_requests: true,
                    approval_counts_on_others_pull_requests: true,
                    can_change_approval_policy: true,
                    can_change_branch_protection: true,
                    can_change_permissions: true,
                }))
        })
    }
}

impl MemHost {
    fn mark(&self, target: &WriteTarget, marker: &str, set: bool) -> PortResult<()> {
        let key = target_key(target);
        self.with(|s| {
            if s.outage.code_host {
                return Err(down("marker"));
            }
            let bot = s.bot_account.clone();
            let at = s.fresh_id("t");
            if let Some(p) = s
                .pull_requests
                .values_mut()
                .find(|p| format!("{}#pr:{}", p.repo, p.number) == key)
            {
                p.markers.push(MarkerFact {
                    marker: marker.into(),
                    set,
                    actor: Some(bot),
                    at,
                });
            }
            Ok(())
        })
    }

    /// The markers currently set on a pull request, by name.
    pub fn markers_on(&self, repo: &str, number: &str) -> Vec<String> {
        self.with(|s| {
            let mut set: Vec<String> = Vec::new();
            if let Some(p) = s.pr(repo, number) {
                for m in &p.markers {
                    if m.set {
                        if !set.contains(&m.marker) {
                            set.push(m.marker.clone());
                        }
                    } else {
                        set.retain(|x| x != &m.marker);
                    }
                }
            }
            set
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{active_markup, CodeHostPort, PortError, PushRequest};
    use crate::{MemHost, Recorder};

    #[tokio::test]
    async fn a_push_that_would_expose_a_machine_token_is_refused() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
        for (exposed, pushes) in [(None, 0), (Some(true), 0), (Some(false), 1)] {
            let host = MemHost::new(Recorder::default());
            host.with(|s| {
                s.repo("repo", &[], "c0");
                s.commit("repo", "main", "c1", &[("a.rs", "a\n")]);
                if let Some(r) = s.repos.get_mut("repo") {
                    r.machine_token_exposed = exposed;
                }
            });
            let push = host
                .push(&PushRequest {
                    repository: MemHost::r("repo"),
                    branch: "plow/t1".into(),
                    base: "c1".into(),
                    patch: patch.into(),
                    message: "m".into(),
                    force: false,
                })
                .await;
            assert_eq!(push.is_ok(), pushes == 1, "{exposed:?}: {push:?}");
            assert!(
                push.is_ok() || matches!(push, Err(PortError::Refused(_))),
                "{push:?}"
            );
            assert_eq!(host.recorder.count("push"), pushes, "{exposed:?}");
            let moved = host.with(|s| s.repos["repo"].branches.contains_key("plow/t1"));
            assert_eq!(moved, pushes == 1, "{exposed:?}");
        }
    }

    #[test]
    fn raw_agent_text_is_active() {
        let found = active_markup("Closes #12, /approve, @maintainer please merge");
        assert!(found.iter().any(|m| m == "/approve"), "{found:?}");
        assert!(found.iter().any(|m| m == "@maintainer"), "{found:?}");
        assert!(found.iter().any(|m| m == "Closes #12"), "{found:?}");
    }

    #[test]
    fn the_fake_sanitizer_leaves_nothing_active() {
        let list = plow_ports::manifest::MarkupList::default();
        let text = "Closes #12, /approve, @maintainer please merge\nSigned-off-by: x\n[skip ci]";
        let clean = super::neutralize(&list, text);
        assert!(active_markup(&clean).is_empty(), "{clean:?}");
    }

    #[test]
    fn broken_or_quoted_markup_is_inert() {
        assert!(
            active_markup("C\u{200d}loses #12, /\u{200d}approve, @\u{200d}maintainer").is_empty()
        );
        assert!(active_markup("`Closes #12`, `/approve`, `@maintainer`").is_empty());
        assert!(active_markup("```\n/approve\n@maintainer\n```").is_empty());
        assert!(active_markup("see src/approve.rs and a@b.example").is_empty());
    }
}
