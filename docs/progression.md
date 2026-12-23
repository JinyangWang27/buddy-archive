# Progression

**Planned for after v0.1.** Nothing here is implemented. See the [roadmap](roadmap.md#after-v01).

A Buddy grows by completing useful work. The first version tracks total XP, derived level and mastery per learned skill. It has no inactivity penalty.

| Observation | Effect |
| --- | --- |
| Hatch | Persist identity, species (default `sprout`) and starting progression together once. |
| Learn a built-in skill | Record the ability. Repeating the command makes no change. |
| Begin a run | Show working state while the execution is live. |
| Complete an eligible run | Apply the versioned award and update mastery once. |
| Fail, cancel or deny a run | Report the outcome without XP. |
| Receive duplicate completion | Leave progression unchanged. |
| Observe session activity or view status | Update the display without granting XP. |

Only the executor confirms completion. Agent hooks may mirror activity but cannot independently award the same task. Token consumption and elapsed time carry no rewards.

Record the applied XP delta and rule version with each award. Preserve historical awards when balancing changes. Tune repeated-run limits and level thresholds separately from the event contract.

## Acceptance example

Levey learns a skill that needs a repository. Execution A succeeds and both the CLI and a host hook observe it. After restart, Levey has one award and one mastery increment. Execution B fails outside a repository and adds neither. Two distinct eligible completions arriving together must both survive.

Future evolution may change appearance or behavior. Access to skills and system permissions remains independent of level.
