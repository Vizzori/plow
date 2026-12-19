//! Starting the built `plow-core` binary for one scenario.
//!
//! The harness writes the deployment config the core reads (a test seam documented in
//! `docs/testing/test-design.md`), runs `plow-core migrate`, then `plow-core serve`, and waits
//! until the steps API and the inputs server accept connections.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

pub struct CoreUrls {
    pub core: String,
    pub inputs: String,
    pub daemon: Option<String>,
}

pub struct CoreProcess {
    pub child: Child,
    pub daemon: Option<Child>,
    pub urls: CoreUrls,
    pub config_path: PathBuf,
    pub dir: PathBuf,
}

impl Drop for CoreProcess {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if let Some(d) = self.daemon.as_mut() {
            let _ = d.start_kill();
        }
    }
}

/// Where the built core is: `PLOW_CORE_BIN`, or the workspace's `target/debug/plow-core`.
pub fn binary() -> Result<PathBuf> {
    built("PLOW_CORE_BIN", "plow-core")
}

/// Where the built daemon is: `PLOW_DAEMON_BIN`, or the workspace's `target/debug/plow-daemon`.
pub fn daemon_binary() -> Result<PathBuf> {
    built("PLOW_DAEMON_BIN", "plow-daemon")
}

fn built(var: &str, name: &str) -> Result<PathBuf> {
    if let Ok(p) = std::env::var(var) {
        return Ok(PathBuf::from(p));
    }
    let target = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let p = target.join("debug").join(name);
    if !p.exists() {
        bail!(
            "{} does not exist: build it first with `cargo build -p {name}`, or set {var}",
            p.display()
        );
    }
    Ok(p)
}

/// A local address for the core to listen on. Ports come from a range below the kernel's
/// ephemeral ports, so no fake that binds port 0 can take one between this choice and the core's
/// bind; each is checked free first.
pub fn free_addr() -> Result<String> {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let start = 21000 + (std::process::id() % 40) as u16 * 200;
    for _ in 0..8000 {
        let port = start + NEXT.fetch_add(1, Ordering::SeqCst) % 8000;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(format!("127.0.0.1:{port}"));
        }
    }
    anyhow::bail!("no free port for the core in 21000..29000")
}

pub async fn wait_until_listening(addr: &str, child: &mut Child) -> Result<()> {
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            bail!("plow-core exited with {status} before it listened on {addr}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    bail!("plow-core did not listen on {addr} within 10 s")
}

pub async fn start(config_toml: String, dir: PathBuf, urls: CoreUrls) -> Result<CoreProcess> {
    std::fs::create_dir_all(&dir)?;
    let config_path = dir.join("deployment.toml");
    std::fs::write(&config_path, config_toml)?;
    let bin = binary()?;
    let out = Command::new(&bin)
        .args(["migrate", "--config"])
        .arg(&config_path)
        .output()
        .await
        .with_context(|| format!("running {} migrate", bin.display()))?;
    if !out.status.success() {
        bail!(
            "plow-core migrate failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    start_serving_at(bin, config_path, dir, urls).await
}

/// Starts `plow-core serve` on an existing config, without migrating (a restart).
pub async fn start_serving(
    config_toml: String,
    dir: PathBuf,
    urls: CoreUrls,
) -> Result<CoreProcess> {
    let config_path = dir.join("deployment.toml");
    std::fs::write(&config_path, config_toml)?;
    start_serving_at(binary()?, config_path, dir, urls).await
}

async fn start_serving_at(
    bin: PathBuf,
    config_path: PathBuf,
    dir: PathBuf,
    urls: CoreUrls,
) -> Result<CoreProcess> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("core.log"))?;
    let mut child = Command::new(&bin)
        .args(["serve", "--config"])
        .arg(&config_path)
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("starting {} serve", bin.display()))?;
    let core_addr = urls.core.trim_start_matches("http://").to_string();
    let inputs_addr = urls.inputs.trim_start_matches("http://").to_string();
    wait_until_listening(&core_addr, &mut child).await?;
    wait_until_listening(&inputs_addr, &mut child).await?;
    let daemon = match &urls.daemon {
        Some(d) => {
            let log = std::fs::File::create(dir.join("daemon.log"))?;
            let mut dchild = Command::new(daemon_binary()?)
                .args(["serve", "--config"])
                .arg(&config_path)
                .stdout(Stdio::from(log.try_clone()?))
                .stderr(Stdio::from(log))
                .kill_on_drop(true)
                .spawn()
                .context("starting plow-daemon serve")?;
            wait_until_listening(d.trim_start_matches("http://"), &mut dchild).await?;
            Some(dchild)
        }
        None => None,
    };
    Ok(CoreProcess {
        child,
        daemon,
        urls,
        config_path,
        dir,
    })
}
