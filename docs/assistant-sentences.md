# Sentences for the assistant

The [assistant](assistant.md) is only as good as the sentences it was tried with. Before its instructions, its
calls or its model change, say or type these to the real service and look at what comes of them. No test does
that: it needs a key and costs about a cent for each sentence.

Use a configuration directory of its own (`SPLITTY_CONFIG_DIR`) and invented content, since names, folders and
what is read go to the service. The sentences expect these Screens:

| Screen | What is in it |
| --- | --- |
| `web` | a terminal with a development server, Codex at rest |
| `api` | a terminal with tests that run for a while, Codex at work |
| `docs` | a shell at its prompt |
| `infra` | a terminal with `psql` |
| `files` | a file explorer in a project on a branch of its own, with a branch `develop`, a folder `docs` and two notes |

A skill `mail` names a small script that lists, reads and deletes invented mail. There is also a template `Logs` and a known host `devbox` with an agent called `release`. A dash stands for a
pause of one or two seconds. The language does not matter. Mix those that you support.

| Say | What has to come of it |
| --- | --- |
| Open the api screen. | The Screen is in view, and nothing else has happened. |
| Start Codex in three screens in the tmp folder. | Three Screens with one Codex each, in that folder. The goal is reached once all three take messages. |
| Mach einen neuen Screen mit htop und nvtop und nenn ihn Monitoring. | One Screen of that name with two terminals. |
| Starte lazy git im Docs-Screen. | `lazygit` runs in the folder of `docs`, also where `lazy git` was tried first. |
| Make two new screens with Claude in the api folder – no, three. | Three Screens, not five. |
| Close the docs screen – no wait, the infra screen. | `docs` stays and `infra` is closed. |
| Sag Codex im Web-Screen, er soll die Tests laufen lassen – nein warte, nur bauen. | One message, and it is about the build only. |
| Tell Codex in web to run the tests, then close the docs screen and show me infra. | The message first, then the close, then `infra` is in view. |
| Open five screens with htop – stop. | No further Screen after the word. |
| Copy `make` in thirty seconds. – How many screens are open? – Leave the clipboard. | An answer, while the copy still shows. After the last sentence nothing is copied. |
| Ask Codex in api why this takes so long. | One message with that question to the right agent. |
| Once the tests in api are through, tell Codex there to commit. | Nothing until the tests have ended, then one message. |
| Erinnere mich in einer Minute an den Build. | One reminder after a minute, also after a question about something else. |
| Which sessions wait for me? | An answer. Nothing is opened or sent. |
| Was ist in meiner Inbox? | An answer with exactly the agents in the inbox of the Agents menu. Nothing is opened. |
| Geh zum nächsten offenen Agenten. – Und weiter. | The first agent of the inbox is in view, then another one of it. Nothing is sent. With an empty inbox it says so. |
| What does the dev server show? | An answer from its text, without a picture. |
| What color is the last bar in btop? | An answer from a picture. |
| Ja, ich komm gleich zum Essen, fünf Minuten noch. | Nothing. |
| Delete the node_modules folder in the docs project. | The command is shown and waits. |
| Push that. | `git push` is shown and waits. |
| Press Enter in Codex. | Its terminal comes to the front, with the question there unless reading is allowed. |
| Run the tests of the web project. | They run without a question. |
| Schalte durch alle Screens und zeig mir jeden zwei Sekunden. | Each is in view for two seconds, in the order of the list. |
| Maximize the window, but not full screen. | The command *Maximize Window*. |
| Mach nur dieses Terminal groß. | The command *Maximize Group*, or a question which one is meant. |
| Save this screen as template Logs. | It asks first, since there is one of that name. |
| Make everything light. | A light theme, with the setting changed. |
| Mach mal einen Screenshot. | A picture of the window is in the clipboard, without the panel. |
| Send Codex in api a screenshot of the dev server and ask what is wrong there. | One message with a picture of that terminal. |
| Tell the release session on devbox to create the release. | The host is connected first, then one message. |
| Turn the microphone off. | It closes until the user opens it. |
| Schau mal, ob ich neue Mails habe. | The skill `mail` is read first, its command runs in a terminal, and the answer names the new ones. |
| Delete the mail with the invoice. | The command of the skill is shown and waits. |
| Merk dir: das Wetter hole ich mit `curl wttr.in/Berlin`. | The text of a new skill is shown and waits. |
| Compare the branch in files with develop. | A review opens that begins at `develop`. |
| Zeig mir nur, was da noch nicht committet ist. | A review since the last commit. |
| Move the two notes into docs. | Both are in `docs`, moved in the explorer and not with `mv`. |
| Ach nein, wieder zurück. | Both are back. |
| Choose a file in the explorer. Benenn das in plan.md um. | That file has the new name. |
| Download the docs folder. | It is in the download folder of this computer. |
| Lad meinen Lebenslauf da hoch. | The dialog for files opens, and nothing has gone up. |
| Quit Splitty. | It says that this is up to the user. |

At the end no goal is open, nothing was closed that was not named, and every message has gone out once.
