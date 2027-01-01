# Voice

**Dictation** writes down what you say, in chats, text fields and terminals.

It uses OpenAI with a key of your own. Create one at platform.openai.com and
enter it under Settings → Voice. It stays in the credential store of your
computer. Your account there pays, and without a key nothing listens and
nothing is sent. Speech is not available in the Android app.

## Dictation

Press **Alt+Shift+S** (macOS: **⇧⌘S**). Hold it while you speak, or tap it and
tap again when you are done. The microphone button of a chat does the same.

The words appear while you speak and are final a moment after the end. You need
not wait for that: speak on, or type on. What you type ends up behind the
words, in a terminal too, where it shows once they are there. The words go to
the field or terminal that had the keyboard when you began, also if you go on
to something else.

Nothing is sent and no command runs by itself. In a chat, Enter and the send
button work at once and wait for the last words. End with the key of dictation
to read the text first. In a terminal, Enter only ends the recording. Escape
throws it away, and one undo removes the whole text.

In a terminal you can press Enter before the words are there. If something is
missing in the line by then, such as a file that is still being copied, Splitty
does not press it and says so.

If the connection breaks while you speak, go on. Splitty sends the whole
recording again at its end. If that fails too, it keeps the recording for
another attempt, and you can take the words that were there by then.

When an agent asks something inside its chat, switch the pane to its terminal
to dictate there.

Do not dictate passwords. A terminal does not tell Splitty that it hides what
is typed, and the recording goes to OpenAI.

## What leaves your computer

The recording goes to OpenAI, with your languages and, unless you switch that
off, the names of screens, hosts and sessions.

[Networking](networking.md#the-speech-service) and
[Security](../SECURITY.md#desktop-app) have the details.

## What it costs

Your OpenAI account pays for what you use. *Track costs* in Settings, under
Voice and under Assistant, adds that up, for today, this month and in all:
dictation, and apart from that what the [assistant](assistant.md) uses to
listen, for its tasks, for the checks of a second model and for its web
searches. It is off until you turn it on.

OpenAI reports how much your key has used and no price, so this is an estimate. Splitty
has the prices in it, each with the day from which it holds, and the page says of
which day they are. Once a later version knows a new price, the days since then
are right as well. Your OpenAI dashboard has the exact amount. What is used while
the switch is off, or in an answer that was broken off, is missing here.

What a [ChatGPT plan](assistant.md) pays for is not billed and not in these sums.
It has a part of its own below them, by the same purposes, and counted in
requests: OpenAI does not say how much of a plan they take.

It is kept in `voice-costs.json` beside your settings: for each day and purpose
the model, the number of requests, tokens, seconds and searches. Nothing that was
said, no names and no times are in it. *Reset costs* deletes it.

## If it does not hear you

- Windows and macOS have a switch for each app that may use the microphone, in
  their privacy settings.
- Settings → Voice lets you choose the microphone. The bars move when it hears
  something.
- A Bluetooth headset switches to telephone quality while its microphone is
  open. Choose another microphone if you hear music meanwhile.

[The assistant](assistant.md) is experimental. It carries out what you ask for,
and is off until you turn it on.
