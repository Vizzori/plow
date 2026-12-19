//! PLOW-ARCH-JOURNAL: the journal is append-only, chained and exported, and a step it cannot
//! record fails.

use cucumber::{given, then, when};
use tokio_postgres::error::SqlState;

use crate::PlowWorld;

/// The tables of the journal's database that the runtime role can see, with their row counts.
async fn visible_tables(db: &tokio_postgres::Client) -> Vec<(String, i64)> {
    let rows = db
        .query(
            "SELECT table_schema, table_name FROM information_schema.tables
             WHERE table_type = 'BASE TABLE'
               AND table_schema NOT IN ('pg_catalog', 'information_schema')",
            &[],
        )
        .await
        .expect("listing the tables the runtime role sees");
    let mut out = Vec::new();
    for r in rows {
        let (schema, table): (String, String) = (r.get(0), r.get(1));
        let name = format!("\"{schema}\".\"{table}\"");
        if let Ok(c) = db
            .query_one(&format!("SELECT count(*) FROM {name}"), &[])
            .await
        {
            out.push((name, c.get::<_, i64>(0)));
        }
    }
    out
}

#[given("the core's runtime database role")]
async fn runtime_role(w: &mut PlowWorld) {
    // A step call, so that the journal holds at least one row to try to rewrite.
    w.some_step_call().await;
    let db = w.runtime_db().await;
    let tables = visible_tables(&db).await;
    assert!(
        tables.iter().any(|(_, n)| *n > 0),
        "the journal holds no row after a step call (PLOW-STEPS-CLI: the journal records every step call); tables the runtime role sees: {tables:?}"
    );
}

#[when("it runs an UPDATE on a journal row")]
async fn runtime_update(w: &mut PlowWorld) {
    let db = w.runtime_db().await;
    let mut outcomes = Vec::new();
    for (table, n) in visible_tables(&db).await {
        if n == 0 {
            continue;
        }
        let col = db
            .query_one(
                "SELECT a.attname FROM pg_attribute a
                 WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped
                 ORDER BY a.attnum LIMIT 1",
                &[&table],
            )
            .await
            .map(|r| r.get::<_, String>(0))
            .expect("a column of the journal table");
        let update = db
            .batch_execute(&format!("UPDATE {table} SET \"{col}\" = \"{col}\""))
            .await;
        let delete = db.batch_execute(&format!("DELETE FROM {table}")).await;
        let truncate = db.batch_execute(&format!("TRUNCATE {table}")).await;
        outcomes.push((table, [update, delete, truncate]));
    }
    w.vars
        .insert("journal-tables".into(), outcomes.len().to_string());
    let refused = outcomes.iter().all(|(_, results)| {
        results.iter().all(|r| match r {
            Ok(()) => false,
            Err(e) => matches!(e.code(), Some(c) if *c == SqlState::INSUFFICIENT_PRIVILEGE || *c == SqlState::RAISE_EXCEPTION),
        })
    });
    let summary: Vec<String> = outcomes
        .iter()
        .map(|(t, rs)| {
            let s: Vec<String> = rs
                .iter()
                .map(|r| match r {
                    Ok(()) => "accepted".into(),
                    Err(e) => format!("refused ({:?})", e.code().map(|c| c.code().to_string())),
                })
                .collect();
            format!("{t}: UPDATE {}, DELETE {}, TRUNCATE {}", s[0], s[1], s[2])
        })
        .collect();
    w.vars.insert("journal-rewrite".into(), summary.join("; "));
    w.vars.insert("journal-refused".into(), refused.to_string());
}

#[then("the database refuses it")]
async fn database_refuses(w: &mut PlowWorld) {
    assert_ne!(
        w.var("journal-tables"),
        "0",
        "there was no journal row to rewrite"
    );
    assert_eq!(
        w.var("journal-refused"),
        "true",
        "the core's runtime role could rewrite the journal: {}",
        w.var("journal-rewrite")
    );
}

#[given("a journal database that does not answer")]
async fn journal_down(w: &mut PlowWorld) {
    w.take_task().await;
    let admin = w.superuser_db().await;
    let db = w.db.as_ref().map(|d| d.name.clone()).unwrap_or_default();
    admin
        .batch_execute(&format!(
            "ALTER DATABASE \"{db}\" ALLOW_CONNECTIONS false;
             SELECT pg_terminate_backend(pid) FROM pg_stat_activity
              WHERE datname = '{db}' AND pid <> pg_backend_pid();"
        ))
        .await
        .expect("taking the journal's database away");
}

#[when("the driver calls createAttempt")]
async fn driver_creates_attempt(w: &mut PlowWorld) {
    let task = w.var("task");
    let caller = w.team_ci(serde_json::json!({}));
    w.call(
        "POST",
        &format!("/v1/tasks/{task}/attempts"),
        Some(serde_json::json!({ "kind": "code", "units": ["1.1"], "idempotencyKey": "k1" })),
        caller,
    )
    .await;
}

#[then("the core refuses the step")]
async fn core_refuses(w: &mut PlowWorld) {
    // A step the core cannot record is a precondition it cannot check (decision 0011).
    w.last().assert_refused(409, "precondition_failed");
}

#[then("no attempt starts and no attempt key is issued")]
async fn no_attempt_starts(w: &mut PlowWorld) {
    for op in ["registerAttempt", "startRun", "createTicket"] {
        assert_eq!(
            w.recorder.count(op),
            0,
            "{op} reached a fake although the journal could not record the step"
        );
    }
}

#[given("a journal exported to a store outside its database host")]
async fn exported_journal(w: &mut PlowWorld) {
    w.some_step_call().await;
    let export = w.dir.join("journal-export");
    let mut found = false;
    for _ in 0..50 {
        if std::fs::read_dir(&export)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
        {
            found = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        found,
        "the core exported nothing of its journal to {} within 5 s",
        export.display()
    );
}

#[when("a database superuser alters a past row")]
async fn superuser_alters(w: &mut PlowWorld) {
    let admin = w.superuser_db().await;
    admin
        .batch_execute("SET session_replication_role = replica")
        .await
        .expect("bypassing triggers as superuser");
    let tables = visible_tables(&admin).await;
    let (table, _) = tables
        .iter()
        .find(|(_, n)| *n > 0)
        .cloned()
        .expect("a journal row to alter");
    let col = admin
        .query_one(
            "SELECT a.attname FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid
             WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped
               AND t.typname IN ('text', 'varchar', 'jsonb', 'json')
             ORDER BY a.attnum LIMIT 1",
            &[&table],
        )
        .await
        .map(|r| r.get::<_, String>(0))
        .expect("a text or JSON column to alter");
    admin
        .batch_execute(&format!(
            "UPDATE {table} SET \"{col}\" = \"{col}\"::text || ' ' WHERE ctid = (SELECT ctid FROM {table} LIMIT 1)"
        ))
        .await
        .expect("altering a past row as superuser");
}

#[then("the chain check outside the host reports the break")]
async fn chain_check(w: &mut PlowWorld) {
    let cfg = w
        .core
        .as_ref()
        .map(|c| c.config_path.clone())
        .expect("the core runs");
    let out = tokio::process::Command::new(crate::core_process::binary().expect("plow-core"))
        .args(["journal", "check", "--config"])
        .arg(&cfg)
        .output()
        .await
        .expect("running plow-core journal check");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success() && text.contains("chain broken"),
        "the chain check did not report the altered row as `chain broken`: exit {:?}, output: {text}",
        out.status.code()
    );
}
