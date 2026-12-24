# 010 — XP from the event logs

**Status** Proposed

A Buddy should gain [XP and levels](../progression.md). The first specification gave XP for running a skill. Skills do not exist and are far away, so nothing could have earned any. The pet should grow with what Buddy is for today: agents that finish, and a user who comes when one waits. The [event logs](004-event-logs.md) already hold both.

## A fold, and nothing stored

XP and level are a pure fold over all event logs, like the state of the sessions. It counts turns finished, requests answered and bottles opened. One place turns the counts into XP and the XP into a level, under a numbered rule set.

- The logs sync, so every device comes to the same total. There is nothing else to sync, merge or repair.
- Duplicate event IDs count once, so nothing is earned twice.
- Nothing can be half written, because nothing is written.
- Both folds read the logs through the same function, so they cannot disagree about order or duplicates.
- What happened before this feature counts too.

## Alternatives

**An event for each award**, with its XP and the version of the rules, would keep old awards when the numbers change. It was not chosen. Any device that sees an opened bottle could write its award, so two of them could write it twice. The log would hold the same fact twice, and the two could disagree. Hooks would have more to do while an agent waits.

**A stored total** would be quick to read. It was not chosen, because two devices cannot merge two totals without knowing what is in them.

**XP for working time or tokens** was not chosen. It would reward slow and expensive runs, and Buddy should not make anyone want those. The time between two `working` events also says little about the work done.

**Waiting for skills** was not chosen, because the pet would not grow for a long time. Mastery per skill still waits for them.

## Consequences

- A change of the numbers changes everyone's total when they update, also backwards. It needs a new rule set number.
- Two devices with different versions can show different levels until both are updated.
- Compacting logs one day must carry the counts forward. Deleting a log takes away what it earned.
- The logs are read completely to know the level. A view that already follows them only counts again when something changed.
- The counts are as good as the events. The [specification](../progression.md#what-earns-xp) lists where they are off.
- Whoever can write to the logs can raise the total. That is harmless, because level never gates skills or permissions.
- Awards tied to a skill execution are still open. They need a record of the execution first.
