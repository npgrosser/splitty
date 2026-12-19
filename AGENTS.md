# Working in this repository

Read [Working together](docs/working-together.md) before planning, building or reviewing.
Check the [backlog](docs/issues/openspec-baseline-findings.md) for the area you touch.
These rules apply even when a change is too small for OpenSpec.

## Project references

- `openspec/config.yaml`: its `context` (platforms and WSL on Windows, security invariants, where the truth lives) and its `rules` for proposals, specs, designs and tasks.
- `openspec/specs/`: what the system guarantees today. `docs/architecture.md`: how it is built (deliberately not specced).
- `architecture/`: the module-level map (LikeC4 model, conventions in its README). `cargo test` checks it against the code; a new crate, top-level module or dependency between components updates it in the same change.
- `openspec/open-decisions.md`: provisional decisions waiting for the maintainer's review.
- `roadmap/README.md` (German): order and milestones; the next milestone is listed under "Als Nächstes".
- `docs/native-ui-handoff.md`: state, packages and open work of the native app (`crates/splitty-gpui`), the desktop app; read before continuing native UI changes.

## Tests

Three levels:

- **unit**: logic, pure or over a temporary directory, in the module's `#[cfg(test)]` block; most tests.
- **in-process**: behavior through the server's own entry points inside the test process: the router with `tower::ServiceExt::oneshot`, the session dispatcher, the mux reducer with its effects, and real PTYs through `pty::testing` (skipped at runtime without a PTY, never `#[ignore]`d).
- **smoke**: a real `splitty` process (`crates/splitty-server/tests/daemon_lifecycle.rs`, `tests/remote_connect.rs`). They are the slowest and the only tests that exercise the binary, its startup output and the transport.

A test task names its level and extends an existing test where one fits. A new smoke test states why an in-process test cannot show it.

## Checks

- During the work: targeted tests of what you touch, for example `cargo test -p splitty-core pty::` or `cargo test -p splitty-server --test daemon_lifecycle`.
- Before marking work complete, follow the [independent review rules](docs/working-together.md#review). Every OpenSpec task list needs a separate review checkbox before the final checks. A missing review or unresolved blocker keeps the change open.
- Before a merge, once (the same as CI; `cargo test` runs the architecture check, which needs `pnpm install --dir architecture` once):
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - where `crates/splitty-gpui` is touched: `cargo test -p splitty-gpui --features ui-test-support` (the view tests are gated on that feature)
  - where `packaging/linux/native` is touched: `packaging/linux/native/build.sh --executable target/release/splitty-gpui --cli target/release/splitty --out <dir>` after release builds of `splitty-gpui` and `splitty-server` (needs `dpkg-deb` and `rpmbuild`; CI also packs the macOS disk image)
  - `openspec validate --specs`

## Changes and merges

- OpenSpec changes use `spec-driven` (proposal, specs, design, tasks) when they are large, span several components or the protocol, or change data formats or security invariants; otherwise `light` (`openspec/schemas/light`: proposal with its "Architecture impact" line and a short "Decisions" list, specs, tasks, no design; `openspec new change <name> --schema light`, and `skip_specs: true` in `.openspec.yaml` when no behavior changes). Tiny fixes need no change.
- Drafts (proposal, maybe design, a "Draft" note in their first lines) are completed with specs and tasks when they are next, then implemented with `/opsx:apply` and closed with `/opsx:archive`.
- For reversible implementation decisions the maintainer has left open, decide, mark it "(provisional, tbd)" in the change, and add a bullet to `openspec/open-decisions.md`.
- Specs of UI parts (the desktop app's windows) state only what crosses the protocol or an API and the UX concepts and decisions a reader cannot see in the built app (what closing a remote screen does, what happens on reconnect); no scenario per screen, layout, label or style.
- The repository is public. Docs, specs, comments, tests and commit messages describe the system, not people: no quotes from conversations, no notes on who asked or decided, no personal machines, accounts, host names or paths.
- Archived OpenSpec changes stay local (`openspec/changes/archive/` is gitignored); the main specs are the record.
- Commits follow the conventional style of the log (`fix(pty): …`, `docs(openspec): …`). After an archive, commit right away; never push.
- On Windows, local work runs in WSL by design; a Windows machine without WSL has no desktop app until the draft `native-windows-without-wsl` is implemented.
