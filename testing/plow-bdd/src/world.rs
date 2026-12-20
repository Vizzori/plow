//! One scenario's world.

use anyhow::{Context, Result};
use plow_fakes::{plumb::FakePlumb, sluice::FakeSluice};
use plow_memhost::{Issuer, MemHost, Recorder};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::api::{self, Caller, Response};
use crate::core_process::{self, CoreProcess, CoreUrls};
use crate::family::{self, ids};
use crate::postgres::{self, ScenarioDb};

/// What the deployment switches on, which a Given step may change before the core starts.
#[derive(Debug, Clone)]
pub struct Deployment {
    pub daemon: bool,
    pub tracker: bool,
    pub environment: String,
    pub profile_extra: String,
    pub merge_bound: String,
}

impl Default for Deployment {
    fn default() -> Self {
        Self {
            daemon: false,
            tracker: true,
            environment: "test".into(),
            profile_extra: String::new(),
            merge_bound: "allowed".into(),
        }
    }
}

#[derive(cucumber::World)]
#[world(init = Self::new)]
pub struct PlowWorld {
    pub recorder: Recorder,
    pub host: MemHost,
    pub sluice: FakeSluice,
    pub plumb: FakePlumb,
    /// The platform's sign-in issuer, whose key set the installation pins (personToken).
    pub sign_in: Issuer,
    pub host_url: String,
    pub sluice_url: String,
    pub plumb_url: String,
    pub sign_in_url: String,
    pub deployment: Deployment,
    pub db: Option<ScenarioDb>,
    pub core: Option<CoreProcess>,
    pub http: reqwest::Client,
    pub last: Option<Response>,
    /// Responses of a step that makes several calls, such as a table of cases.
    pub responses: Vec<(String, Response)>,
    /// Values a scenario names: `task`, `attempt`, `run`, `ticket`, and so on.
    pub vars: BTreeMap<String, String>,
    pub machine_tokens: BTreeMap<String, String>,
    pub dir: PathBuf,
    /// The rows of a table of cases, with the answer each got.
    pub cases: Vec<Case>,
    /// Keys `read_back` runs made, by run id.
    pub run_keys: BTreeMap<String, plow_memhost::RunKey>,
    pub suite_report: Option<plow_conformance::Report>,
    /// Every intake body a scenario sent, to check afterwards that a refused one recorded no task.
    pub intakes: Vec<Value>,
}

/// One row of a refusal table and what happened.
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub status: u16,
    pub code: String,
    pub response: Option<Response>,
    /// Runs the core started on the CI while the call was answered.
    pub runs_started: usize,
    /// Attempts the core registered with the gateway while the call was answered.
    pub registrations: usize,
    /// What the row's own checks saw the call leave behind, by kind (`attempt`, `verdict`),
    /// for a later step that says nothing of that kind may happen.
    pub effects: Vec<(String, String)>,
}

/// What the fakes had seen before a call, to tell what the call caused.
#[derive(Debug, Clone, Copy)]
pub struct Mark {
    pub runs: usize,
    pub registrations: usize,
}

impl std::fmt::Debug for PlowWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlowWorld")
            .field("vars", &self.vars)
            .field("last", &self.last)
            .finish()
    }
}

async fn serve_jwks(issuer: Issuer) -> Result<String> {
    use axum::{routing::get, Json, Router};
    let jwks = issuer.jwks();
    plow_fakes::spawn(Router::new().route(
        "/jwks.json",
        get(move || {
            let j = jwks.clone();
            async move { Json(j) }
        }),
    ))
    .await
}

impl PlowWorld {
    pub async fn new() -> Result<Self> {
        let recorder = Recorder::default();
        let host = MemHost::new(recorder.clone());
        let sluice = FakeSluice::new(recorder.clone());
        let plumb = FakePlumb::new(recorder.clone());
        let sign_in = Issuer::new("https://sign-in.memory.test");
        family::arrange(&host, "", "allowed");
        let host_url = plow_memhost::server::spawn(host.clone()).await?;
        let sluice_url = plow_fakes::spawn(sluice.router()).await?;
        let plumb_url = plow_fakes::spawn(plumb.router()).await?;
        let sign_in_url = serve_jwks(sign_in.clone()).await?;
        let dir = std::env::temp_dir().join(format!(
            "plow-bdd-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        Ok(Self {
            recorder,
            host,
            sluice,
            plumb,
            sign_in,
            host_url,
            sluice_url,
            plumb_url,
            sign_in_url,
            deployment: Deployment::default(),
            db: None,
            core: None,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("an HTTP client"),
            last: None,
            responses: Vec::new(),
            vars: BTreeMap::new(),
            machine_tokens: BTreeMap::new(),
            dir,
            cases: Vec::new(),
            run_keys: BTreeMap::new(),
            suite_report: None,
            intakes: Vec::new(),
        })
    }

    /// The deployment config the core reads: a test seam (docs/testing/test-design.md).
    fn deployment_toml(&self, db: &ScenarioDb, urls: &CoreUrls) -> String {
        let d = &self.deployment;
        let mut t = format!(
            r#"environment = "{env}"

[listen]
core = "{core}"
inputs = "{inputs}"
{daemon}
[database]
runtime_url = "{rt}"
migration_url = "{mig}"

[journal_export]
dir = "{export}"

[adapters.code_host]
adapter = "memory"
url = "{host}"

[adapters.ci]
adapter = "memory"
url = "{host}"

[sluice]
admin_url = "{sluice}"
trusted_edge_url = "{sluice}"

[plumb]
url = "{plumb}"
project = "plow"

[sign_in]
issuer = "{iss}"
jwks_uri = "{signin}/jwks.json"

[company]
repository = "memory:{company}"
branch = "main"

[secrets]
dir = "{secrets}"
"#,
            env = d.environment,
            core = urls.core.trim_start_matches("http://"),
            inputs = urls.inputs.trim_start_matches("http://"),
            daemon = urls
                .daemon
                .as_ref()
                .map(|u| format!("daemon = \"{}\"\n", u.trim_start_matches("http://")))
                .unwrap_or_default(),
            rt = db.runtime_url,
            mig = db.migration_url,
            export = self.dir.join("journal-export").display(),
            host = self.host_url,
            sluice = self.sluice_url,
            plumb = self.plumb_url,
            iss = self.sign_in.iss,
            signin = self.sign_in_url,
            company = ids::COMPANY_REPO,
            secrets = self.dir.join("secrets").display(),
        );
        if d.tracker {
            t.push_str(&format!(
                "\n[adapters.tracker]\nadapter = \"memory\"\nurl = \"{}\"\n",
                self.host_url
            ));
        }
        t
    }

    /// Starts the core once, on first use, after the Given steps arranged the deployment.
    pub async fn core(&mut self) -> Result<String> {
        if let Some(c) = &self.core {
            return Ok(c.urls.core.clone());
        }
        self.host
            .with(|s| s.tracker_configured = self.deployment.tracker);
        let db = postgres::scenario_db().await?;
        let urls = CoreUrls {
            core: format!("http://{}", core_process::free_addr()?),
            inputs: format!("http://{}", core_process::free_addr()?),
            daemon: if self.deployment.daemon {
                Some(format!("http://{}", core_process::free_addr()?))
            } else {
                None
            },
        };
        let toml = self.deployment_toml(&db, &urls);
        let core = core_process::start(toml, self.dir.clone(), urls)
            .await
            .context("starting plow-core")?;
        let url = core.urls.core.clone();
        self.db = Some(db);
        self.core = Some(core);
        Ok(url)
    }

    /// Stops the core and starts it again on the same database and config, without migrating.
    pub async fn restart_core(&mut self) -> Result<()> {
        let Some(mut old) = self.core.take() else {
            return Ok(());
        };
        let _ = old.child.kill().await;
        let urls = CoreUrls {
            core: old.urls.core.clone(),
            inputs: old.urls.inputs.clone(),
            daemon: None,
        };
        let toml = std::fs::read_to_string(&old.config_path)?;
        drop(old);
        let core = core_process::start_serving(toml, self.dir.clone(), urls).await?;
        self.core = Some(core);
        Ok(())
    }

    /// Changes what the adapters publish (manifests, profile, lists). The core may read them
    /// once at start, so a running core is restarted on the same database to see the change.
    pub async fn change_host(&mut self, f: impl FnOnce(&mut plow_memhost::HostState)) {
        self.host.with(f);
        if self.core.is_some() {
            self.restart_core()
                .await
                .expect("restarting plow-core after the adapters changed");
        }
    }

    pub async fn inputs_url(&mut self) -> Result<String> {
        self.core().await?;
        Ok(self
            .core
            .as_ref()
            .map(|c| c.urls.inputs.clone())
            .unwrap_or_default())
    }

    pub async fn daemon_url(&mut self) -> Result<String> {
        self.core().await?;
        self.core
            .as_ref()
            .and_then(|c| c.urls.daemon.clone())
            .context("the daemon is switched off in this deployment")
    }

    /// Calls the steps API and keeps the answer as the last response.
    pub async fn call(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
        caller: Caller,
    ) -> Response {
        let base = match self.core().await {
            Ok(b) => b,
            Err(e) => panic!("the harness could not start plow-core: {e:#}"),
        };
        let r = api::call(&self.http, &base, method, path, body.as_ref(), &caller).await;
        self.last = Some(r.clone());
        r
    }

    pub async fn call_inputs(&mut self, attempt: &str, caller: Caller) -> Response {
        let base = self.inputs_url().await.unwrap_or_else(|e| panic!("{e:#}"));
        let r = api::call(
            &self.http,
            &base,
            "GET",
            &format!("/v1/attempts/{attempt}/inputs"),
            None,
            &caller,
        )
        .await;
        self.last = Some(r.clone());
        r
    }

    pub fn last(&self) -> &Response {
        self.last
            .as_ref()
            .expect("no call was made in this scenario")
    }

    pub fn var(&self, k: &str) -> String {
        self.vars
            .get(k)
            .cloned()
            .unwrap_or_else(|| panic!("the scenario has no {k} yet; vars: {:?}", self.vars))
    }

    // ---- credentials --------------------------------------------------------------------

    /// A person's sign-in token for a code host actor (the sign-in is the code host's own).
    pub fn person(&self, actor: &str) -> Caller {
        Caller::Person(self.sign_in.sign(json!({
            "sub": actor, "aud": "plow", "exp": plow_memhost::ci::now() + 600
        })))
    }

    /// A workload identity token of a job of a run of the team's own CI on the target
    /// repository's protected default branch. `extra` overrides claims; a null removes nothing
    /// but sets the claim to null.
    pub fn team_ci(&self, extra: Value) -> Caller {
        self.team_ci_run(extra).0
    }

    /// The same, and the id of the run whose job holds the token.
    pub fn team_ci_run(&self, extra: Value) -> (Caller, String) {
        let run = self.host.with(|s| {
            let id = s.fresh_id("run");
            let facts = plow_memhost::RunFacts {
                id: id.clone(),
                project: ids::REPO_PROJECT.into(),
                branch: Some("main".into()),
                commit: ids::BASE.into(),
                core_run: None,
                attempt_id: None,
                start_value: None,
                state: plow_ports::ci::RunState::Running,
                executions: 1,
                started_how: "push".into(),
                started_by: Some(ids::MEMBER.into()),
                by_hand: Some(false),
                failure_reason: None,
                timeout_seconds: Some(3600),
                output: vec![],
                artifacts: BTreeMap::new(),
                failed_logs: String::new(),
                definition_sources: vec![".memory-ci.yml".into()],
            };
            s.runs.insert(id, facts.clone());
            facts
        });
        let token = self.host.job_token(&run, "driver", 1, extra);
        (Caller::Workload(token), run.id)
    }

    /// The machine identity's token, which the core issues and shows once (OQ-43's default):
    /// `plow-core machine-token issue --config <file> --identity <name>` prints it.
    pub async fn machine(&mut self, name: &str) -> Caller {
        if let Some(t) = self.machine_tokens.get(name) {
            return Caller::Machine(t.clone());
        }
        self.core().await.unwrap_or_else(|e| panic!("{e:#}"));
        let cfg = self
            .core
            .as_ref()
            .map(|c| c.config_path.clone())
            .unwrap_or_default();
        let out = tokio::process::Command::new(core_process::binary().unwrap_or_default())
            .args(["machine-token", "issue", "--config"])
            .arg(&cfg)
            .args(["--identity", name])
            .output()
            .await
            .expect("running plow-core machine-token issue");
        assert!(
            out.status.success(),
            "plow-core issued no token to the machine identity {name} the config names (OQ-43): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
        self.machine_tokens.insert(name.into(), token.clone());
        Caller::Machine(token)
    }

    // ---- the journal ----------------------------------------------------------------------

    pub async fn runtime_db(&mut self) -> tokio_postgres::Client {
        self.core().await.unwrap_or_else(|e| panic!("{e:#}"));
        let url = self
            .db
            .as_ref()
            .map(|d| d.runtime_url.clone())
            .unwrap_or_default();
        postgres::connect(&url)
            .await
            .expect("connecting as the core's runtime role")
    }

    pub async fn superuser_db(&mut self) -> tokio_postgres::Client {
        self.core().await.unwrap_or_else(|e| panic!("{e:#}"));
        let url = self
            .db
            .as_ref()
            .map(|d| d.admin_url.clone())
            .unwrap_or_default();
        postgres::connect(&url)
            .await
            .expect("connecting as the database superuser")
    }
}
