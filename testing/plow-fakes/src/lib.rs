//! Controllable fakes of the services plow calls but does not own.
//!
//! - [`sluice::FakeSluice`]: sluice's admin API (`putTeam`, `registerAttempt`, `createTicket`,
//!   `getAttemptSpend`, `revokeAttemptKey`) as FEAT-0's `specs/sluice/openapi.yaml` gives it,
//!   and the attempt edge's exchange of a ticket for a key.
//! - [`plumb::FakePlumb`]: plumb's review service (`submitReview`, `getReview`) as FEAT-1's
//!   `specs/plumb/openapi.yaml` gives it.
//!
//! Both write every call they receive to the shared [`plow_memhost::Recorder`].

pub mod plumb;
pub mod sluice;

/// Serves a router on an ephemeral local port and gives its base URL.
pub async fn spawn(router: axum::Router) -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(format!("http://{addr}"))
}
