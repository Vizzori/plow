# Proposal: reads leave no row in the journal

A change for the family docs (`Vizzori/docs`, FEAT-0), to be made there through loam. It is not
made from this repository: the patch next to this file is the exact text, and the suite already
follows it. The owner chose this answer to question 17 of `../test-design.md` on 2026-12-19.

## The contradiction

FEAT-0 says two things about the reads `getTask`, `getAttempt` and `explainConfig`.

The journal records every step:

- the glossary's *step* and the Purpose count the two reads and the config explanation among the
  steps;
- the glossary's *journal* is "the record of every step and its result";
- PLOW-STEPS-CLI: "The journal SHALL record every step call";
- PLOW-STEP-RUNS: the journal records "for every step, its caller";
- PLOW-ARCH-JOURNAL: the core records a step before it reports the step's result.

Reading changes nothing:

- PLOW-TASK-STATES, for getTask: "Reading SHALL change nothing", and the scenario "A driver
  reads why a task waits" ends with "the journal is unchanged by the read";
- PLOW-ATTEMPT-STATES, for getAttempt: it records only what it finds ended, and "Any other read
  SHALL change nothing";
- openapi.yaml, getTask: "Reading changes nothing".

Recording reads would also put a row in the hash-chained journal, and in its export, for every
poll of `plow attempt --wait`, and a repeated read would create something new, which
PLOW-STEPS-CLI's idempotence forbids.

## The answer

The journal records every step that acts; a read adds no row of its own. The docs already use
the words: PLOW-PORT-CODE-HOST sets "every step that acts" against "the reads `getTask`,
`getAttempt` and `explainConfig`".

`getAttempt` stays a read that can find something ended: a run's end, a lost start or a verify
result. It records each as the event it found, with the caller whose read found it, never as a
read, and it fails when the journal cannot record it.

## What the patch changes

| Place | Change |
|---|---|
| glossary/journal.md | the record of every step that acts; a read leaves no row; what getAttempt finds ended is recorded as that event |
| glossary/step.md | the journal records every step that acts; the reads and the config explanation add nothing |
| PLOW-STEPS-CLI | records every call of a step that acts, every step but the three reads; a read adds no row |
| PLOW-STEP-RUNS | the caller is recorded for every step that acts |
| PLOW-TASK-STATES | getTask also adds nothing to the journal |
| PLOW-ATTEMPT-STATES | what getAttempt records, it records as the event found, with its caller; any other read adds nothing. Scenario "A driver learns that the attempt ended" gains two lines |
| PLOW-CONFIG-EXPLAIN | explaining changes nothing and adds nothing to the journal. Scenario "Each value names its layer" gains "the journal is unchanged by the read" |
| PLOW-ARCH-JOURNAL | records a step that acts; a read records no call; a read the journal cannot answer fails, and so does a getAttempt that cannot record what it found |
| openapi.yaml | getTask, getAttempt, explainConfig and the `Caller` schema say the same |
| delta.likec4 | the core → journal edge: appends each step that acts, and what getAttempt finds ended |
| intent.md | "Every step that acts is on record" |

## Checked

- The patch applies cleanly to `Vizzori/docs` at `34dba93` (branch `claude/trusting-fermi-yomwpf`).
- `loam validate FEAT-0` gives the same findings before and after; only the edge's label changes.
- `loam gherkin FEAT-0 --service plow` changes two scenarios (new digests): "A driver learns that
  the attempt ended" and "Each value names its layer". Four other feature files change only the
  requirement text they quote.
- The suite has the step definitions for the new lines already; until the docs change and the
  Gherkin is regenerated, they are unused.
