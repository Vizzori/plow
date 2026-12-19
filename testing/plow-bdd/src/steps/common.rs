//! Steps and helpers shared by many scenarios.

use serde_json::json;

use crate::api::{Caller, Response};
use crate::family::ids;
use crate::PlowWorld;

impl PlowWorld {
    /// Takes a task through intake from the team's CI, the way a driver does, and keeps its id.
    /// The source is the OpenSpec change the standard arrangement holds at the base SHA, and the
    /// CI run that calls was started by hand by a person with write permission (PLOW-INTAKE).
    pub async fn take_task(&mut self) -> Response {
        let caller = self.team_ci(json!({ "actor_id": ids::MEMBER }));
        self.host.with(|s| {
            if let Some(r) = s.runs.values_mut().max_by_key(|r| r.id.clone()) {
                r.started_how = "manual".into();
                r.by_hand = Some(true);
            }
        });
        let r = self
            .call(
                "POST",
                "/v1/tasks",
                Some(json!({
                    "source": "openspec",
                    "change": "add-thing",
                    "repository": format!("memory:{}", ids::REPO),
                    "sha": ids::BASE,
                })),
                caller,
            )
            .await;
        assert!(
            r.status == 201 || r.status == 200,
            "the arrangement needs a task, and intake did not give one; {}",
            r.describe()
        );
        let id = r.str_field("/id");
        self.vars.insert("task".into(), id);
        r
    }

    /// Any driver call, so that the journal holds the record of one step call.
    pub async fn some_step_call(&mut self) -> Response {
        let caller: Caller = self.team_ci(json!({}));
        self.call(
            "POST",
            "/v1/tasks",
            Some(json!({
                "source": "openspec",
                "change": "add-thing",
                "repository": format!("memory:{}", ids::REPO),
                "sha": ids::BASE,
            })),
            caller,
        )
        .await
    }
}
