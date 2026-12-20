#!/usr/bin/env python3
"""Builds docs/testing/scenario-map.md from FEAT-0's plow requirements.

Usage: python3 docs/testing/scenario-map.py <docs-checkout> > docs/testing/scenario-map.md

The classification below is the test design's; the scenario list is read from the docs, so a
scenario added or renamed upstream shows here as unclassified instead of silently vanishing.
"""
import sys, pathlib

docs = pathlib.Path(sys.argv[1]) / "features/FEAT-0-founding-the-product-family/specs/plow"

def scenarios():
    for f in ("spec.md", "arch.spec.md"):
        req = None
        for line in (docs / f).read_text().splitlines():
            if line.startswith("Requirement-ID:"):
                req = line.split(":", 1)[1].strip()
            elif line.startswith("#### Scenario: "):
                yield req, line[len("#### Scenario: "):].strip()

# Batches, in the order the tests are written (reconciled with `loam tasks` once loam runs).
BATCH = {
    1: "core: journal, task and attempt states, config resolver, run proof and step runs, callers, conformance",
    2: "intake, attempts, budgets and sluice, no progress, ports",
    3: "provide, validate, verify, apply",
    4: "review, merge, reconcile, commands, waiting",
    5: "sweep, events and the daemon, metrics gate",
    6: "the client: steps CLI",
    7: "the agent image, the VM and the CI package",
}

REQ = {  # requirement -> (batch, default level)
    "PLOW-ARCH-JOURNAL": (1, "integration"),
    "PLOW-TASK-STATES": (1, "integration"),
    "PLOW-ATTEMPT-STATES": (1, "integration"),
    "PLOW-CONFIG-EXPLAIN": (1, "integration"),
    "PLOW-CAPABILITIES": (1, "integration"),
    "PLOW-RUN-PROOF": (1, "integration"),
    "PLOW-STEP-RUNS": (1, "integration"),
    "PLOW-CI-CALLERS": (1, "integration"),
    "PLOW-ARCH-SEALED-CORE": (1, "integration"),
    "PLOW-ARCH-ADAPTER-CONFORMANCE": (1, "conformance"),
    "PLOW-ARCH-READ-FROM-BASE": (2, "integration"),
    "PLOW-INTAKE": (2, "integration"),
    "PLOW-ATTEMPT": (2, "integration"),
    "PLOW-BUDGETS": (2, "integration"),
    "PLOW-NO-PROGRESS": (2, "integration"),
    "PLOW-PORTS": (2, "integration"),
    "PLOW-PORT-CODE-HOST": (2, "integration"),
    "PLOW-PORT-CI": (2, "integration"),
    "PLOW-PORT-TRACKER": (2, "integration"),
    "PLOW-ARCH-DRIVER": (2, "integration"),
    "PLOW-PROVIDE": (3, "integration"),
    "PLOW-VALIDATE": (3, "integration"),
    "PLOW-VERIFY": (3, "integration"),
    "PLOW-APPLY": (3, "integration"),
    "PLOW-ARCH-VERDICT-BEFORE-PUSH": (3, "integration"),
    "PLOW-ARCH-PROTECTED-PATHS": (3, "integration"),
    "PLOW-ARCH-SINGLE-WRITER": (3, "integration"),
    "PLOW-REVIEW": (4, "integration"),
    "PLOW-MERGE": (4, "integration"),
    "PLOW-RECONCILE": (4, "integration"),
    "PLOW-COMMANDS": (4, "integration"),
    "PLOW-WAITING": (4, "integration"),
    "PLOW-ARCH-NO-APPROVAL": (4, "integration"),
    "PLOW-ARCH-RECONCILE": (4, "integration"),
    "PLOW-ARCH-PLUMB-INTEGRATOR": (4, "integration"),
    "PLOW-SWEEP": (5, "integration"),
    "PLOW-EVENT-INTAKE": (5, "integration"),
    "PLOW-EVENTS": (5, "integration"),
    "PLOW-GATE": (5, "integration"),
    "PLOW-ARCH-GATE": (5, "component (metrics gate binary)"),
    "PLOW-STEPS-CLI": (6, "integration (CLI binary against the core)"),
    "PLOW-CLI-COMMANDS": (6, "integration (CLI binary against the core)"),
    "PLOW-ARCH-NO-KEY-IN-VM": (7, "component (agent image in a VM)"),
    "PLOW-ARCH-VERSION-SET": (None, "rig"),
    "PLOW-ARCH-GATEWAY-ADAPTER": (None, "contract"),
}

PLUMB_LIB = "blocked: plumb's library (model-free checks, spec-source adapters) has no designed interface yet (FEAT-1 Q19)"
MODEL_FREE = "blocked: the verdict needs plumb's model-free checks (FEAT-1 Q19)"
OVERRIDES = {  # (requirement, scenario) -> (level or None, status note)
    ("PLOW-ARCH-SEALED-CORE", "An import from the client fails the required check"): ("quality gate (unit tests of tools/sealed-core-check + required CI job)", "written"),
    ("PLOW-ARCH-SEALED-CORE", "A file outside the core that changes it needs a core owner"): ("repository setting (CODEOWNERS + branch protection)", "written as CODEOWNERS; enforcement is a GitHub setting a maintainer turns on"),
    ("PLOW-ARCH-SEALED-CORE", "A core image outside the version set is not admitted"): (None, "deferred: the trusted side's admission is the platform's deployment, out of scope (FEAT-0 Scope)"),
    ("PLOW-ARCH-ADAPTER-CONFORMANCE", "The core runs with no vendor"): ("integration", "needs intake (plumb's spec-source adapters) and a signed verdict (model-free checks): " + PLUMB_LIB),
    ("PLOW-ARCH-ADAPTER-CONFORMANCE", "A profile that takes an id from a path is not loaded"): ("integration", "written; red"),
    ("PLOW-ARCH-ADAPTER-CONFORMANCE", "An adapter without a markup list writes no agent text"): ("integration", "batch 3: needs an applied attempt, hence a signed verdict: " + MODEL_FREE),
    ("PLOW-ARCH-ADAPTER-CONFORMANCE", "A command in agent text runs nothing"): ("integration", "batch 3: " + MODEL_FREE),
    ("PLOW-ARCH-ADAPTER-CONFORMANCE", "A command in an issue the bot-applier opens runs nothing"): ("integration", "batch 4"),
    ("PLOW-INTAKE", "Calls that intake refuses"): (None, "written; red. Two rows (adapter output against its schema, spec tool version) are blocked on plumb's spec-source adapters and fail the table as BLOCKED"),
    ("PLOW-ARCH-READ-FROM-BASE", "loam runs without network or rights"): (None, PLUMB_LIB),
    ("PLOW-ARCH-READ-FROM-BASE", "Output of an unpinned spec tool version is refused"): (None, PLUMB_LIB),
    ("PLOW-ARCH-READ-FROM-BASE", "The attempt branch cannot change the spec it is judged by"): (None, "spec read through plumb's adapters at the base SHA: " + PLUMB_LIB),
    ("PLOW-ARCH-PROTECTED-PATHS", "The adapter's folder is protected"): (None, "the spec-source adapter names its folders: " + PLUMB_LIB),
    ("PLOW-ARCH-PLUMB-INTEGRATOR", "The library is the pinned version"): (None, PLUMB_LIB),
    ("PLOW-VALIDATE", "A clean patch gets a signed verdict"): (None, "written; red. It goes green only with plumb's model-free checks (FEAT-1 Q19)"),
    ("PLOW-VALIDATE", "An ignore file in the patch does not hide a secret"): (None, "written; red. **Conflict**: its `.gitleaksignore` is a protected path, so PLOW-VALIDATE wants `protected_path` where the scenario expects `patch_refused` (test-design.md, question 27). The secrets check and the SAST/SCA scanners are plumb's model-free checks (FEAT-1 Q19)"),
    ("PLOW-ARCH-VERDICT-BEFORE-PUSH", "The signing key never leaves the signer"): (None, "blocked: which part runs in which process, and where the key is loaded, is in no requirement or contract (open question); its Given fails with BLOCKED"),
    ("PLOW-SWEEP", "Units that vanished without a merge call a person"): (None, "re-reads units through the adapter: " + PLUMB_LIB),
    ("PLOW-BUDGETS", "The team is alerted at a threshold of its monthly budget"): (None, "blocked: no port, contract or fake says how the core reaches the team's chat channel (open question); its Given fails with BLOCKED"),
    ("PLOW-ARCH-SINGLE-WRITER", "Only the bot-applier asks for bot tokens"): ("integration (fake secret manager)", "blocked: no port, contract or fake describes the secret manager or its access log (open question); its Given fails with BLOCKED"),
    ("PLOW-ARCH-SINGLE-WRITER", "A bot token outlives no write"): ("integration (fake secret manager)", "blocked: no port operation or contract revokes or rotates a bot token, and OQ-45's ceiling is the owner's (open question); its Given fails with BLOCKED"),
    ("PLOW-ARCH-VERSION-SET", "A failing contract test blocks the tag"): (None, "deferred: the rig needs released loam, plumb and sluice to pin"),
    ("PLOW-ARCH-VERSION-SET", "A green run tags the version set"): (None, "deferred: the rig needs released loam, plumb and sluice to pin"),
}
for sc in ("The core cannot rewrite the journal", "A rewritten row breaks the chain outside the host"):
    OVERRIDES[("PLOW-ARCH-JOURNAL", sc)] = ("integration (plus the journal's database)", "written; red")

GREEN_NOW = {
    "The bot has no way to approve on any host", "An adapter that guesses a permission fails the suite",
    "An adapter that accepts a second key fails the suite", "An adapter that passes a setting it cannot read fails the suite",
    "An import from the client fails the required check", "A file outside the core that changes it needs a core owner",
}
NEEDS_VERDICT_BATCH1 = {
    "A driver reads why a task waits", "A merge that matches makes the task done",
    "A review attempt is not stopped by a probe", "Approvals the host does not enforce keep plow from merging",
    "A marker whose setter cannot be named is ignored", "A marker without a named setter is ignored whatever the manifest says",
    "A key the patch's code publishes proves nothing", "A re-run proves nothing",
    "The team's CI asks, and the core starts the run", "A team's CI cannot call a privileged step itself",
    "A run started by a job's own credential is no step run", "A step ticket for one step does not open another",
    "A step ticket presented from another run is refused", "A team's CI cannot report a verify result",
    "The core runs with no vendor", "An adapter without a markup list writes no agent text", "A command in agent text runs nothing",
}

NEEDS_VERDICT_BATCH2 = {
    "A round that fixes CI gets the failed logs and no secrets", "A bot's comment does not reach the brief",
    "Logs of a failed run reach a fix round without secrets", "A head that moved is not merged",
    "A posture that forbids the push still calls a person", "A mismatch without a tracker goes into the pull request",
    "A review attempt gets the files that judge it at the base SHA", "A tightened bound applies to a task in flight",
    "A team's CI cannot change the job that reports on its own code", "A team without the daemon still catches up",
    "A team's CI cannot apply by itself", "A third round that fixes CI is refused",
}
BATCH_OVERRIDE = {
    "The ticket is exchanged before the first dependency is installed": (7, "component (agent image in a VM)", "batch 7: the order of the exchange, the inputs and the first install is the agent image's"),
    "The same task with and without the daemon": (5, "integration", "batch 5: needs the daemon as a driver"),
    "A step run applies with and without the daemon": (5, "integration", "batch 5: needs the daemon as a driver"),
    "The patch's code can report nothing and reach nothing": (7, "component (CI package)", "batch 7: the verify job's second part, its network and its environment are the CI package's"),
}

DOWNSTREAM_OF_VERDICT = {"PLOW-APPLY", "PLOW-VERIFY", "PLOW-MERGE", "PLOW-RECONCILE", "PLOW-ARCH-VERDICT-BEFORE-PUSH"}

def classify(req, sc):
    batch, level = REQ.get(req, (None, "?"))
    if req == "PLOW-ARCH-GATEWAY-ADAPTER":
        return batch, level, "deferred: FEAT-2 (in flight) replaces this requirement"
    if sc in BATCH_OVERRIDE:
        return BATCH_OVERRIDE[sc]
    if sc in GREEN_NOW:
        lv = OVERRIDES.get((req, sc), (None, ""))[0] or level
        return batch, lv, "written; **green now**: it tests the conformance suite or the quality gate, not the core"
    if batch in (1, 2) and (sc in NEEDS_VERDICT_BATCH1 or sc in NEEDS_VERDICT_BATCH2):
        return batch, OVERRIDES.get((req, sc), (None, ""))[0] or level, "written; red. Its arrangement needs a signed verdict or a validate refusal, so it can go green only with plumb's model-free checks (FEAT-1 Q19)"
    if (req, sc) in OVERRIDES:
        lv, note = OVERRIDES[(req, sc)]
        return batch, lv or level, note
    if batch is None:
        return batch, level, "deferred"
    note = "written; red" if batch in (1, 2, 3) else f"batch {batch}"
    if req in DOWNSTREAM_OF_VERDICT:
        note += "; its arrangement needs a signed verdict, so it goes green only with plumb's model-free checks (FEAT-1 Q19)"
    return batch, level, note

rows = list(scenarios())
print("# plow: FEAT-0 scenario-to-test map\n")
print("Generated by `docs/testing/scenario-map.py` from the family docs (`Vizzori/docs`, `main` at the pinned commit `34dba93`).")
print(f"{len(rows)} scenarios. Batches:\n")
for b, d in BATCH.items():
    print(f"- **{b}** — {d}")
print("\nEvery scenario's arrangement starts at intakeTask, whose implementation reads units through plumb's spec-source adapters (PLOW-INTAKE). So no scenario that takes a task can go green before plumb's library ships, or before the owner decides an interim (open question Q1 in test-design.md).")
print("\nA blocked scenario that has step definitions fails with a message that starts with BLOCKED and names what it waits for; it is never skipped.")
print("\nOrder: `loam tasks FEAT-0 --service plow` lists all 235 scenarios with no dependency between them, interleaving spec and arch requirements. The batches below keep the core first, as asked, and follow loam's frontier inside each batch.")
print("\nLevels: *integration* is black-box, through openapi.yaml against the built `plow-core`, a real Postgres and the fakes; *conformance* runs the port conformance suite (`testing/plow-conformance`); *quality gate* is a required CI check. Every scenario not marked otherwise is integration-level.\n")
print("| # | Requirement | Scenario | Batch | Level | Status |")
print("|---|---|---|---|---|---|")
for i, (req, sc) in enumerate(rows, 1):
    b, lv, note = classify(req, sc)
    print(f"| {i} | {req} | {sc} | {b if b else '—'} | {lv} | {note} |")
