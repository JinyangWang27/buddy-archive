# 009 — A strip that looks after itself

**Status** Proposed

Codex and other agents cannot draw a pet, so `buddy watch` should [open beside them](../agent-integration.md#the-strip) and go away with them. Something has to open it, know that it is there and close it.

## Off until the user says so

A pane that appears by itself takes room from work. Nobody who only added the hooks expects it. So `buddy strip on` is needed once per device. The choice does not sync, because terminals differ between devices.

## The hook opens it, the strip closes itself

- The hook knows the pane and runs at the right moment. It starts a detached run of the same binary and does not wait, as for [sync](008-who-runs-sync.md). Rex may take long or hang, and the agent must not notice.
- That run asks Rex which blocks the window has, and holds a lock from the question until the new strip is written down. So hooks at the same moment open one strip.
- The strip looks at its own window every few seconds and compares its blocks with the panes on record. It needs nobody to tell it that a session ended, also when a pane just closes. It leaves after ten seconds without a session, so that restarting an agent does not make it flicker.
- No answer from Rex is not an answer. The strip stays then.

**A strip closed by hand is found by what is missing.** Right before a strip leaves by itself, it writes that down, and not when its last session ends, because the user may still close it in the ten seconds after that. While it cannot, it stays and tries again, because leaving without a word would look like a wish of the user. After a minute without a session it leaves anyway. If a strip is gone and its entry does not say that it was leaving, the user closed it, and the window is left alone. Reacting to the closing itself was not chosen. The process may be killed before it can write anything, it cannot tell a closed pane from a closed window or a server that shuts down, and Rex may keep a closed pane running for a while so that closing it can be undone.

**Below, 8 rows high.** At this height the whole pet fits with its arm raised, and up to five bottles lie beside it. A column of 30 on the right would show one bottle, leave most of its height empty, take more cells from a usual pane and make every line of the agent shorter.

`buddy strip on` drops the windows the user closed a strip in. It keeps the IDs of all other strips, so that one with another label is still recognized, and marks them as leaving. One that is gone, by `off` or by hand, then counts as no wish, and one that is there marks itself as open again with its next look. Closing it by hand before that look is not noticed. That is accepted: the user has just asked for strips, it takes three seconds at most unless Rex does not answer, and closing it again works. Telling the two apart would mean asking the Rex server of every strip within `strip on`.

## Rex and cmux

The rules above hold in both and exist once, in `strip`. Each terminal answers the same questions behind one trait: what is around this block, open a strip below it, and give the strip its height. In cmux, a surface takes the place of a block and a workspace that of a window, because a window of cmux holds many workspaces and shows one.

One file remembers the strips of both. Every ID in it names its kind, `window:` and `block:` in Rex, `workspace:` and `surface:` in cmux, so they never match. Files from before cmux hold only the first two and stay valid.

cmux differs in four ways:

- **The new pane runs a shell.** `new-split` types a line into it instead of starting a program. The line starts with `exec`, so the pane closes with the strip.
- **There is no share to ask for.** The strip shrinks itself, because only it knows how many rows its height gives. It does so once, so that it never works against the user.
- **There is no label in the list of panes.** Only the recorded ID tells a strip from other surfaces. The strip writes it down again with every look if it is missing.
- **A surface that is gone looks like a refusal.** cmux ends with exit code 1 for both. So the strip never concludes that its own surface is gone. It does not have to, because it ends with its terminal.

## Alternatives

**A layout or startup configuration of Rex** would open the strip with the window. It was not chosen, because it opens without an agent, does not close with it, and would have to be written into the user's configuration.

**Opening it when the agent starts a session** needs one more hook entry per host, which existing users would have to add. The first prompt comes soon after and opens the strip as well. An idle session has nothing to show.

**A daemon** that follows the events of Rex would react faster. It was not chosen for the same reasons as in [decision 008](008-who-runs-sync.md#alternatives).

## Consequences

- With strips on, each recorded event starts a short process that asks Rex two questions or cmux one. Each strip asks the same every three seconds.
- A strip that crashes does not come back in its window until `buddy strip on`. That also keeps one that cannot start from opening again and again.
- If a session starts in the very moment in which the strip leaves, its next event opens a new one.
- A third terminal needs one more implementation of the trait, and IDs that name their kind.
