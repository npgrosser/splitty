# Design

## Context

The assistant talks to a model over one WebSocket (`assistant`, H1 to H7), with an API key as its bearer. The preview of OpenAI for open-source applications takes an OAuth token of the user in the same place. Its documentation says what it refuses, and the rest was measured on 2027-01-01 with an account that has such a plan and with invented workspaces.

## Goals / Non-Goals

**Goals:**

- The same assistant with either way to pay: same model, same gate, same answers.
- A sign-in that is at least as safe as the key.

**Non-Goals:**

- Saving at the expense of what the model gets to read.
- Hiding from the user which of the two pays.

## Decisions

**P1. The official way, and no other.** The sign-in of Codex on the same computer would do, and some applications use it. It belongs to another program, can go at any time, and the user has not allowed it to Splitty. The preview registers Splitty for the user (`dynamic_agent_client`), so they see it in the settings of ChatGPT, can limit it there and can take it back. Going through `codex app-server` was the other official way. It needs Codex on the computer, speaks HTTP with the service instead of a WebSocket, and puts an agent with tools of its own between Splitty and the model.

**P2. In the browser of the user.** Authorization code with PKCE, `state` and `nonce`, and the answer goes to a port of `127.0.0.1` that is open only meanwhile, for ten minutes at most. The browser is started with an address of this port, which is good for one visit, and only there gets the one at OpenAI and a cookie. Other programs see what a browser is started with, and a failed start ends up in a log, so neither `state` nor the address of the account is in there. Whoever comes back without `state` and that cookie is refused and ends nothing, and connections that say nothing hold nobody up. The identity token counts only with a signature of OpenAI for this attempt (issuer, audience, `nonce`, expiry). A sign-in without the right to the plan is none.

**P3. What is kept.** The refresh token, the number of this registration, the identifier of this computer and the address of the account are one entry in the credential store of the system, where the key is as well. The access token is good for an hour and stays in memory. All of it together is below the 2560 bytes that Windows takes for an entry, which the identity token alone would use half of, so that is not kept. A system without a store keeps the sign-in until the application ends, and says so.

**P4. One token, several Splittys.** Each renewal replaces the refresh token, and the old one is refused from then on. So whoever renews holds `plan.lock` beside `voice.json`, reads the store, and writes the new one before anybody else goes on. A request that is given up does not take its renewal along. Where the store has no sign-in any more or that of somebody else, another Splitty has done that for the user, and this one follows. Only where the store did not take what is known here it is not asked. On a file system without locks it goes on all the same: two renewals within the same second are rare, and a plan that never works there would be worse. Only the answers that OpenAI names for a token without a future sign the user out. A network that is away, or a page of something in between, costs nobody their sign-in.

**P5. What is different with a plan.** The service refuses `stream_id`, so that only one thing goes on at once on a connection. A verdict would wait for the answer of the mind, and then the user would be asked for nothing. So verdicts have connections of their own, of which one is open before the first question. Searches go out without limits for calls and length, which it refuses as well, and what they find is taken from the parts as they come, since the last event has none of them. Everything else that the assistant sends is accepted: functions, continuation on the same connection, the first look at the instructions, pictures, the form of a verdict and the web search.

**P6. Speed.** (provisional, tbd) The service takes the fast tier with a plan, reports the standard one, and is faster: a step took 0.75 to 0.88 s in the middle, or 1.35 to 1.67 s, in two rounds at the same time. So the setting for speed holds for both ways to pay. Whether it uses more of the plan is not documented.

**P7. Nobody pays without knowing.** (provisional, tbd) Signing in makes the plan pay, signing out makes the key pay, and a choice beside it says so for whoever has both. That is kept in `voice.json` and not derived from who is signed in: a plan that is used up, has ended or cannot be read says what is wrong, and the user decides. Going on with the key by itself was the alternative: more convenient, and a bill that nobody expects.

**P8. Listening.** A plan covers no speech. Who has only a plan is told that once when it would listen, and types from then on. A recognition on the computer is a later stage of `assistant`.

**P9. Signing out** ends the conversation that the plan pays for, takes the token out of the store, or the whole entry where that is refused, and then revokes it at OpenAI. Who it was stays without a token, so that the same registration is used the next time, and somebody else can sign in by saying so. What could not be ended is told, with the place where the user can do it themselves.

**P10. Between two payers.** A conversation has one payer from its beginning to its end. After a change the next words begin a new one, as soon as nothing is under way any more: a verdict or a search of the old one must not be taken for one of the new one.

**P11. What the plan pays for is counted in requests.** OpenAI reports the tokens of a request on a plan, and neither what it takes from the plan nor the tier that it was answered with. An amount in dollars, or a share of the plan, would be a guess beside an estimate that rests on what was reported. So the use on a plan is a number of requests, and the exact share is in the settings of ChatGPT, where a link leads.

## Risks / Trade-offs

- **It is a preview.** OpenAI can change or end it. → The key stays a way of its own, and nothing depends on the plan.
- **Another program of the same user can read the credential store.** → That holds for the key as well. A token of the plan is worth less: it is good for the model alone, has the limits of the plan, and ends with a click in ChatGPT.
- **A hostile page could open the callback in the browser.** → Without `state` it reaches nothing, and the page that answers loads nothing and sends no referrer.
- **A program of the same user can be sooner than the browser** at the address that it was started with. → The user then sees that there is nothing, and the address of the account that has signed in is in the settings. Such a program could read the store as well.
- **Whoever goes on in another browser than the one that was opened** is told so. → That is the price of the cookie.

## Architecture impact

`voice.c4` gets the component `voice_plan` (`splitty_voice::plan`) beside `voice_service`, with relationships from `voice_mind`, `gpui_voice` and to `voice_service`. `docs/architecture.md` names it in the section on the assistant, and the external system stays OpenAI.

## Provisional decisions

- 2027-01-01: P6, P7.
