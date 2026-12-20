//! PLOW-ARCH-JOURNAL: the journal is append-only, chained and exported, and a step it cannot
//! record fails.

use cucumber::{given, then, when};
use tokio_postgres::error::SqlState;

use crate::PlowWorld;

/// Tables of a migration tool's own history, which are not the journal.
fn is_migration_table(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "migration",
        "schema_history",
        "schema_version",
        "flyway",
        "refinery",
        "diesel",
    ]
    .iter()
    .any(|m| n.contains(m))
}

/// The journal's tables the role sees, with their row counts.
async fn journal_tables(db: &tokio_postgres::Client) -> Vec<(String, i64)> {
    let rows = db
        .query(
            "SELECT table_schema, table_name FROM information_schema.tables
             WHERE table_type = 'BASE TABLE'
               AND table_schema NOT IN ('pg_catalog', 'information_schema')
             ORDER BY table_schema, table_name",
            &[],
        )
        .await
        .expect("listing the tables the role sees");
    let mut out = Vec::new();
    for r in rows {
        let (schema, table): (String, String) = (r.get(0), r.get(1));
        if is_migration_table(&table) {
            continue;
        }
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

async fn first_column(db: &tokio_postgres::Client, table: &str, types: &[&str]) -> Option<String> {
    let rows = db
        .query(
            "SELECT a.attname, t.typname FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid
             WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped
             ORDER BY a.attnum",
            &[&table],
        )
        .await
        .ok()?;
    rows.iter()
        .find(|r| types.is_empty() || types.contains(&r.get::<_, String>(1).as_str()))
        .map(|r| r.get::<_, String>(0))
}

/// Tries UPDATE, DELETE and TRUNCATE on every journal row as the given connection. Gives one
/// line per table and whether every statement was refused by the role's rights or a trigger.
async fn try_rewrite(db: &tokio_postgres::Client) -> (Vec<String>, bool, usize) {
    let mut lines = Vec::new();
    let mut all_refused = true;
    let mut tried = 0;
    for (table, n) in journal_tables(db).await {
        if n == 0 {
            continue;
        }
        tried += 1;
        let col = first_column(db, &table, &[])
            .await
            .expect("a column of the journal table");
        let mut results = Vec::new();
        for sql in [
            format!("UPDATE {table} SET \"{col}\" = \"{col}\""),
            format!("DELETE FROM {table}"),
            format!("TRUNCATE {table}"),
        ] {
            let r = db.batch_execute(&sql).await;
            let refused = match &r {
                Ok(()) => false,
                // A missing table or column is a harness error, not a refusal.
                Err(e) => {
                    !matches!(e.code(), Some(c) if *c == SqlState::UNDEFINED_TABLE || *c == SqlState::UNDEFINED_COLUMN)
                }
            };
            all_refused &= refused;
            results.push(match r {
                Ok(()) => "accepted".to_string(),
                Err(e) => format!("refused ({:?})", e.code().map(|c| c.code().to_string())),
            });
        }
        lines.push(format!(
            "{table}: UPDATE {}, DELETE {}, TRUNCATE {}",
            results[0], results[1], results[2]
        ));
    }
    (lines, all_refused, tried)
}

#[given("the core's runtime database role")]
async fn runtime_role(w: &mut PlowWorld) {
    // A step call, so that the journal holds at least one row to try to rewrite.
    w.some_step_call().await;
    let db = w.runtime_db().await;
    let tables = journal_tables(&db).await;
    assert!(
        tables.iter().any(|(_, n)| *n > 0),
        "the journal holds no row after a step call (PLOW-STEPS-CLI: the journal records every step call); tables the runtime role sees: {tables:?}"
    );
}

#[when("it runs an UPDATE on a journal row")]
async fn runtime_update(w: &mut PlowWorld) {
    let runtime = w.runtime_db().await;
    let (lines, refused, tried) = try_rewrite(&runtime).await;
    w.vars.insert("journal-tables".into(), tried.to_string());
    w.vars.insert("journal-rewrite".into(), lines.join("; "));
    w.vars.insert("journal-refused".into(), refused.to_string());
    // The triggers refuse too, whatever the role's rights: the migration role, which owns the
    // tables, is refused by them alone (PLOW-ARCH-JOURNAL).
    let url =
        w.db.as_ref()
            .map(|d| d.migration_url.clone())
            .unwrap_or_default();
    let owner = crate::postgres::connect(&url)
        .await
        .expect("connecting as the migration role");
    let (lines, refused, _) = try_rewrite(&owner).await;
    w.vars
        .insert("journal-trigger-rewrite".into(), lines.join("; "));
    w.vars
        .insert("journal-trigger-refused".into(), refused.to_string());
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
    assert_eq!(
        w.var("journal-trigger-refused"),
        "true",
        "no trigger refuses a rewrite by the role that owns the journal: {}",
        w.var("journal-trigger-rewrite")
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

/// The files of the journal's export and their total size.
fn export_size(dir: &std::path::Path) -> (usize, u64) {
    let mut n = 0;
    let mut size = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                n += 1;
                size += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (n, size)
}

async fn wait_for_export_growth(w: &PlowWorld, before: (usize, u64)) -> bool {
    let dir = w.dir.join("journal-export");
    for _ in 0..50 {
        let now = export_size(&dir);
        if now.0 > before.0 || now.1 > before.1 {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    false
}

#[given("a journal exported to a store outside its database host")]
async fn exported_journal(w: &mut PlowWorld) {
    w.core().await.expect("the core runs");
    let before = export_size(&w.dir.join("journal-export"));
    w.some_step_call().await;
    assert!(
        wait_for_export_growth(w, before).await,
        "the core exported nothing of its journal to {} within 5 s",
        w.dir.join("journal-export").display()
    );
}

#[when("a database superuser alters a past row")]
async fn superuser_alters(w: &mut PlowWorld) {
    let admin = w.superuser_db().await;
    admin
        .batch_execute("SET session_replication_role = replica")
        .await
        .expect("bypassing triggers as superuser");
    let tables = journal_tables(&admin).await;
    let mut altered = None;
    for (table, n) in tables.iter().filter(|(_, n)| *n > 0) {
        let _ = n;
        if let Some(col) = first_column(&admin, table, &["text", "varchar"]).await {
            admin
                .batch_execute(&format!(
                    "UPDATE {table} SET \"{col}\" = \"{col}\" || 'x' WHERE ctid = (SELECT ctid FROM {table} LIMIT 1)"
                ))
                .await
                .expect("altering a past row as superuser");
            altered = Some(format!("{table}.{col}"));
            break;
        }
    }
    let altered = altered
        .unwrap_or_else(|| panic!("no journal table has a text column to alter: {tables:?}"));
    w.vars.insert("altered".into(), altered);
    // A step after the change, whose row the core chains onto the altered one and exports.
    let before = export_size(&w.dir.join("journal-export"));
    w.some_step_call().await;
    assert!(
        wait_for_export_growth(w, before).await,
        "the core exported nothing after the altered row"
    );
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
        "the chain check did not report the row altered in {} as `chain broken`: exit {:?}, output: {text}",
        w.var("altered"),
        out.status.code()
    );
}
