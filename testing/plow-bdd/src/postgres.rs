//! The journal's Postgres: a real server in a container.
//!
//! In CI, the workflow runs Postgres as a service container and passes its admin URL in
//! `PLOW_TEST_DATABASE_URL`. Locally, without that variable, the harness starts one
//! `postgres:16-alpine` container for the whole run with `docker run`, and removes it at the end.

use anyhow::{bail, Context, Result};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::OnceCell;
use tokio_postgres::NoTls;

static SERVER: OnceCell<Server> = OnceCell::const_new();
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct Server {
    pub host_port: String,
    pub user: String,
    pub password: String,
    pub admin_db: String,
    pub container: Option<String>,
}

impl Server {
    pub fn url(&self, user: &str, password: &str, db: &str) -> String {
        format!("postgres://{user}:{password}@{}/{db}", self.host_port)
    }
    pub fn admin_url(&self) -> String {
        self.url(&self.user, &self.password, &self.admin_db)
    }
}

/// Splits `postgres://user:password@host:port/db`.
fn parse(url: &str) -> Option<Server> {
    let rest = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))?;
    let (creds, rest) = rest.split_once('@')?;
    let (user, password) = creds.split_once(':')?;
    let (host_port, db) = rest.split_once('/')?;
    Some(Server {
        host_port: host_port.into(),
        user: user.into(),
        password: password.into(),
        admin_db: db.split('?').next().unwrap_or(db).into(),
        container: None,
    })
}

async fn start() -> Result<Server> {
    if let Ok(url) = std::env::var("PLOW_TEST_DATABASE_URL") {
        return parse(&url)
            .context("PLOW_TEST_DATABASE_URL must read postgres://user:password@host:port/db");
    }
    let name = format!("plow-bdd-pg-{}", std::process::id());
    let out = Command::new("docker")
        .args(["run", "-d", "--rm", "--name", &name, "-e", "POSTGRES_PASSWORD=plow", "-p", "127.0.0.1::5432", "postgres:16-alpine"])
        .output()
        .context("starting a Postgres container with docker; set PLOW_TEST_DATABASE_URL to use another server")?;
    if !out.status.success() {
        bail!(
            "docker run failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let port = Command::new("docker")
        .args(["port", &name, "5432"])
        .output()?;
    let port = String::from_utf8_lossy(&port.stdout);
    let port = port
        .lines()
        .next()
        .and_then(|l| l.rsplit(':').next())
        .context("no mapped port")?
        .trim()
        .to_string();
    let server = Server {
        host_port: format!("127.0.0.1:{port}"),
        user: "postgres".into(),
        password: "plow".into(),
        admin_db: "postgres".into(),
        container: Some(name),
    };
    for _ in 0..120 {
        if tokio_postgres::connect(&server.admin_url(), NoTls)
            .await
            .is_ok()
        {
            return Ok(server);
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    bail!("the Postgres container did not accept connections in 30 s")
}

pub async fn server() -> Result<&'static Server> {
    SERVER.get_or_try_init(start).await
}

/// Removes the container this run started, if any.
pub fn stop() {
    if let Some(Server {
        container: Some(name),
        ..
    }) = SERVER.get()
    {
        let _ = Command::new("docker").args(["rm", "-f", name]).output();
    }
}

/// One scenario's database and its two roles: the migration role, which owns the schema, and
/// the runtime role, which the core serves with (PLOW-ARCH-JOURNAL).
#[derive(Debug, Clone)]
pub struct ScenarioDb {
    pub name: String,
    pub migration_url: String,
    pub runtime_url: String,
    pub admin_url: String,
}

pub async fn scenario_db() -> Result<ScenarioDb> {
    let server = server().await?;
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let tag = format!("{}_{n}", std::process::id());
    let db = format!("plow_{tag}");
    let (migrator, runtime) = (
        format!("plow_migrator_{tag}"),
        format!("plow_runtime_{tag}"),
    );
    let (client, conn) = tokio_postgres::connect(&server.admin_url(), NoTls).await?;
    tokio::spawn(conn);
    for stmt in [
        format!("CREATE ROLE {migrator} LOGIN PASSWORD 'migrator'"),
        format!("CREATE ROLE {runtime} LOGIN PASSWORD 'runtime'"),
        format!("CREATE DATABASE {db} OWNER {migrator}"),
        format!("REVOKE ALL ON DATABASE {db} FROM PUBLIC"),
        format!("GRANT CONNECT ON DATABASE {db} TO {runtime}"),
    ] {
        client
            .simple_query(&stmt)
            .await
            .with_context(|| format!("creating the scenario's database and roles: {stmt}"))?;
    }
    Ok(ScenarioDb {
        migration_url: server.url(&migrator, "migrator", &db),
        runtime_url: server.url(&runtime, "runtime", &db),
        admin_url: server.url(&server.user, &server.password, &db),
        name: db,
    })
}

/// Connects to a URL and keeps the connection running in the background.
pub async fn connect(url: &str) -> Result<tokio_postgres::Client> {
    let (client, conn) = tokio_postgres::connect(url, NoTls)
        .await
        .with_context(|| format!("connecting to {url}"))?;
    tokio::spawn(conn);
    Ok(client)
}
