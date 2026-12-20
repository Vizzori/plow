# plow config, provisional schema `plow/config v0` (a test seam)

No feature in the family docs gives the files of plow's config. PLOW-CONFIG-EXPLAIN names four
layers (company, namespace, repository, profile), read from protected branches; PLOW-PORTS,
PLOW-CI-CALLERS, PLOW-ARCH-DRIVER and others name what the company layer holds. The integration
suite needs files to arrange, so it uses this provisional schema. It is the owner's to replace
through a loam feature; the suite changes with it. The files the suite writes are in
`testing/plow-bdd/src/family.rs`.

## Where the layers live

| Layer | Repository | Path |
|---|---|---|
| company | the company's config repository the deployment names (`[company] repository`) | `plow/company.yaml` |
| namespace | the same repository, by the namespace's stable id | `plow/namespaces/<namespace id>.yaml` |
| repository | the target repository, at the task's base SHA | `.plow/config.yaml` |
| profile | the target repository, at the task's base SHA | `.plow/profiles/<name>.yaml` |

Every file starts with `schema: plow/config v0` and `layer: <layer>`.

## Company layer

- `bounds`: `plowMerge` (`allowed` or `forbidden`), `dailyCeilingMax`, `minimumCheck`.
- `teams[]`: `id`, `namespace` (stable id), `monthlyBudget`, `dailyCeiling`,
  `budgetAlertPercents`, `attemptsRepository`, `attemptsCiProject`, `trustedRepository`,
  `trustedCiProject`, `trustedRepositoryMaintainers`, `teamLead`, `securityOwner`,
  `platformOnCall`, `chatChannel`.
- `ciProjects`: CI project id → the repository it serves (PLOW-PORTS).
- `machineIdentities[]`: `name`, `steps`, `repositories`, `daemon` (PLOW-ARCH-DRIVER, OQ-43).
- `signInMapping`: sign-in subject → code host actor, where the sign-in is not the code
  host's own (OQ-44).
- `waivers[]`: `id`, `repository`, `bound`, `value`, `expires`, `reason`, `signedBy`. How a
  waiver's signature is checked is an open question.

## Namespace layer

`specSource`, and any profile setting the team sets for all its repositories.

## Repository layer

`team`, `profiles` (the profile names).

## Profile

`name`, `harness`, `model`, `stages` (the stages turned on; no order is required unless
`testsFirst` is true), `testsFirst`, `budget` (`task`, `perAttempt`, `modelPatchCheck`,
`dailyCeiling`), `limits` (`attemptsPerStage`, `fixCiRounds`, `concurrentTasks`), `commands`
(`test`, a list, empty for a repository with no runnable tests; `timeLimitSeconds`),
`allowedPaths`, `sizeCap`, `merge` (`off`, `shadow` or `on`), `personStages` (the stages the
profile gives to a person instead of an agent, for example `[plan]`), `personUnits` (units
assigned to a person: a map from the unit's number to the person's code host reference, for
example `{"1.1": memory:u-dev}`; getTask shows such a unit with `assignee: person`).

## explainConfig keys

A `ConfigValue.key` is the setting's path in this schema: `merge`, `harness`, `specSource`,
`budget.dailyCeiling`, and so on. A bounded setting carries the company's bound in `bound`.
