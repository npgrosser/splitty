# Proposal

> Builds on [`assistant`](../assistant/proposal.md) and [`dictation`](../dictation/proposal.md), and is archived after both.

## Why

The assistant is paid by use: the model, the checks of a second model and the searches go to the account behind the user's API key. Most of them pay for a ChatGPT plan already, which covers the same models. OpenAI lets open-source applications on the user's own computer use that plan for requests to its Responses API ("Sign in with ChatGPT"), in a preview. In daily use about 70 % of the costs of the assistant are such requests. The rest is speech, which a plan does not cover.

## What Changes

- **Sign in with ChatGPT** in the settings of the assistant. The user signs in on the pages of OpenAI in their own browser and allows Splitty to use their plan. Splitty never sees a password.
- **The plan pays for the model of the assistant**: its tasks, the checks and the searches. The model, its instructions and everything that waits for the user stay the same.
- **The user decides who pays.** Where they have a plan and a key, a setting chooses. Nothing changes from one to the other by itself, also not when a plan is used up.
- **No key is needed for typing.** Listening and dictation still need one, and say so.
- **What a plan pays for is no cost.** The estimate shows it apart, by the same purposes, as what it would cost with a key. The settings lead to the usage at OpenAI.

Out of scope:

- Speech on a plan, which OpenAI does not offer there.
- Several accounts at once. Another one is a sign-out and a sign-in as somebody else.
- Plans of other companies, and the sign-in of Codex or another program: each application has its own.
- The Android app.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `assistant`: who pays for it, what happens when a plan cannot, and that typing needs no key.
- `access-control`: the sign-in, where it is kept, what it is good for and how it ends.

## Impact

- `splitty-voice` gets the sign-in and the plan, and requests over HTTPS to `auth.openai.com`. New direct dependencies: `hyper`, `hyper-util`, `http-body-util` and `ring`, which are all in the application already.
- The desktop app listens on a port of `127.0.0.1` while the user signs in.
- `voice.json` gets `plan`, which signing in turns on and signing out turns off. `plan.lock` beside it has no content.
- Documentation: `docs/assistant.md`, `docs/networking.md`, `SECURITY.md`, `docs/architecture.md`, `architecture/*.c4`.
