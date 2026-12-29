# Contributing Documentation

This section defines documentation maintenance expectations.

## Documentation standards

- Keep user docs task-oriented and concise.
- Keep developer docs contract-driven and implementation-aware.
- Prefer stable terminology for support primitives/types.
- Include screenshot placeholders where visuals are expected.

## When to update docs

Update docs when changing:

- user-visible workflows or controls
- hotkey rules and interaction precedence
- file/storage contracts
- support placement/replacement behaviors
- export/runtime API contracts

## Validation

Run `npm run check:docs`. It is the same check CI runs, and it covers:

- every repo path a document cites exists
- every code symbol a document cites exists in the codebase
- no page pins a line number — they drift within a week; name the symbol instead
- relative links between pages resolve

Symbol verification needs the remaining plugin submodules (`git submodule update --init`);
without them the check says so and skips that part rather than reporting false
failures.

Deliberate exceptions go in `scripts/docs-accuracy-allowlist.json`, each with a
reason. An unexplained entry is how a checker quietly stops catching things.


## Existing clones: LUMEN and Anycubic are normal folders now (beta.13)

`plugins/lumen` and `plugins/anycubic` were Git submodules up to beta.12. A clone that still has them as
submodules must drop the old checkouts before it pulls, otherwise the old submodule folders are in the way.
Run this once in the clone, before `git pull` or `git checkout` of the new branch (it discards local edits
inside these two folders):

```bash
git submodule deinit -f plugins/lumen plugins/anycubic
rm -rf .git/modules/plugins/lumen .git/modules/plugins/anycubic
git pull
```

Afterwards both folders are ordinary files of this repository; the other plugin submodules stay as they are
(`git submodule update --init`). Origin, licences and how to fetch upstream changes: `ORIGIN.md` in each folder.
