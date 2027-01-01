# Tasks

## 1. Sign-in and plan

- [x] 1.1 Find out with a real account what a plan accepts: the model, functions, continuation, lanes, tiers, the form of a verdict and the web search, and how fast it is.
- [x] 1.2 Sign in over the browser of the user, and take the answer on a port of this computer. Unit tests against a provider on the loopback cover the whole way, what another program can do at the port, identities for something else, a changed and an unsigned one, another account, and a right that was left out.
- [x] 1.3 Renew, keep and end a sign-in. Unit tests cover one renewal for several who wait and for who has given up, two Splittys at once, a store that is behind, a fault on the way, a right that was taken back, and signing out.
- [x] 1.4 Let the mind work on a plan: no lanes, a connection for verdicts, no limits for searches, no costs, and the end with a sign-out. A unit test covers each against a service on the loopback.

## 2. The desktop app

- [ ] 2.1 Keep the sign-in in the credential store, and offer signing in and out and who pays in the settings of the assistant. View tests cover the address that opens, giving up, the choice, a plan that has gone, and signing out.
- [ ] 2.2 Let the assistant work without a key. A view test covers a plan without a key: why it does not listen, an answer to what was typed, and the end of both with a sign-out.

## 3. Documentation

- [ ] 3.1 Describe it in `docs/assistant.md`, the connections in `docs/networking.md`, and the sign-in in `SECURITY.md`. Add the provisional decisions to `openspec/open-decisions.md`.
- [ ] 3.2 Update `docs/architecture.md` and `architecture/*.c4`; `cargo test -p splitty-architecture` passes.

## 4. Completion

- [ ] 4.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 4.2 Try it with a real account in the built window: sign in, a task with a check, a search, and sign out.
- [ ] 4.3 Run the full checks of `AGENTS.md` once, including the GPUI view tests, and `openspec validate --specs`.
