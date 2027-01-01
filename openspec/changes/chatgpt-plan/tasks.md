# Tasks

## 1. Sign-in and plan

- [x] 1.1 Find out with a real account what a plan accepts: the model, functions, continuation, lanes, tiers, the form of a verdict and the web search, and how fast it is.
- [x] 1.2 Sign in over the browser of the user, and take the answer on a port of this computer. Unit tests against a provider on the loopback cover the whole way, what another program can do at the port, identities for something else, a changed and an unsigned one, another account, and a right that was left out.
- [x] 1.3 Renew, keep and end a sign-in. Unit tests cover one renewal for several who wait and for who has given up, two Splittys at once, a store that is behind, a fault on the way, a right that was taken back, and signing out.
- [x] 1.4 Let the mind work on a plan: no lanes, a connection for verdicts, no limits for searches, no costs, and the end with a sign-out. A unit test covers each against a service on the loopback.

## 2. The desktop app

- [x] 2.1 Keep the sign-in in the credential store, and offer signing in and out and who pays in the settings of the assistant. View tests cover the address that opens, giving up, the choice, a plan that has gone, and signing out.
- [x] 2.2 Let the assistant work without a key. A view test covers a plan without a key: why it does not listen, an answer to what was typed, and the end of both with a sign-out.

- [x] 2.3 Show how many requests the plan has paid for beside the costs, by purpose. A unit test covers the counts, and a view test that it has a part of its own.

## 3. Documentation

- [x] 3.1 Describe it in `docs/assistant.md`, the connections in `docs/networking.md`, and the sign-in in `SECURITY.md`. Add the provisional decisions to `openspec/open-decisions.md`.
- [x] 3.2 Update `docs/architecture.md` and `architecture/*.c4`; `cargo test -p splitty-architecture` passes.

## 4. Completion

- [x] 4.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The builder is a Claude model. A GPT model that had not built any of it read `main...` with the documentation of the service, and then the corrections three times.
  - The first round had eight findings, and all were right. The gravest: a plan that is gone fell back to the key, the address that the browser is started with held the secret of the sign-in, two applications could renew at once, and a request that was given up took a new token along. Each has a test now.
  - The rechecks found overlaps of two Splittys of the same user, and a conversation that outlived its plan. Those are fixed as well.
  - Kept as it is: on a file system without locks, or after 30 seconds behind a lock, the sign-in goes on without it. Signing out writes to a store that it cannot read at that moment, also where another Splitty has signed somebody else in meanwhile: whoever signs out expects that nothing is left.
  - The lead then ran the built code against the real service with an account that has a plan. Renewing, a call and a verdict worked. A search came back empty, since the last event has no parts there. That is fixed.
  - A last round read the search and the costs. The page still said that the plan pays after the key was chosen, and showed an empty sum of the key. Both are fixed. That a search no longer reads the last event stays: with a key the parts come by themselves as well, which was tried.
- [x] 4.2 Try it with a real account in the built window: sign in, a task with a check, a search, and sign out.
  - With a real account: signing in and tasks in the built window on Windows, and a renewal, a check and a search with the built code. Signing out in the middle of a question in the built window on Linux, with a stand-in for OpenAI.
- [x] 4.3 Run the full checks of `AGENTS.md` once, including the GPUI view tests, and `openspec validate --specs`.
