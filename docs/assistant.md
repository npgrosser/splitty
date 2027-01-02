# Assistant

An AI assistant inside the desktop app. Say or type what you want, and it works
in Splitty until that is done.

> **Experimental. Use it at your own risk.** It can misunderstand you, run a
> wrong command, or take a harmful step for a harmless one and not ask. It is
> off until you turn it on.

Turn it on under Settings → Assistant. OpenAI runs its model, and there are two
ways to pay for that:

- **Your ChatGPT plan.** *Continue with ChatGPT* opens the sign-in of OpenAI in
  your browser, where you allow Splitty to use your plan. It pays for tasks,
  checks and searches, from the usage that you share with Codex. *Manage usage*
  leads to what is left, and there you can set a limit for Splitty or disconnect
  it. OpenAI offers this as a preview and may change it.
- **Your API key**, the same as for [dictation](voice.md). Your account there pays
  for each request.

If you have both, you choose who pays. Splitty never goes from one to the other
by itself: when your plan is used up or your sign-in has ended, it says so. Listening always needs the key,
since a plan covers no speech. Without one you type.

*Speed* in the same place has two steps with the same model. With a key, *Fast*
takes about half a second for each step and *Standard* about a second, for half
the price of its tasks and checks. With a plan both take a little longer.

## What it can do

- open, split, move, rename and close screens and terminals
- run commands and press keys in terminals, also on your hosts
- write to your agents, such as Codex and Claude Code, also with a screenshot
- save a screen as a template, and open templates
- show files, folders, web pages and the changes in a project, also
  [compared with another branch](files-and-editors.md#review-changes)
- move, rename and download files in a [file explorer](files-and-editors.md#browse-a-folder-in-the-desktop-app),
  and make folders
- connect to your hosts and disconnect
- change how Splitty looks
- run every other command of the [command palette](keyboard.md#default-keys), such as
  Maximize Window or [Copy Screenshot of Pane](guide.md#screenshots)
- read chats and terminals and look at them, once you allow it

Only you can quit Splitty, update it, change shortcuts, and add or remove hosts.

## Talk to it

Press **Alt+S** (macOS: **⌥⌘S**) and say or type what you want:

- "Open api and ask Codex why this takes so long."
- "Start Codex in three screens, all in tmp."
- "New screen Monitoring with htop and nvtop."
- "Once the tests in api are through, tell Codex to commit."
- "Which sessions wait for me?"
- "Save this as Monitoring."
- "Show me every screen for two seconds."
- "Send Codex a screenshot of the dev server and ask what is wrong there."
- "Compare this with develop."
- "Download the logs folder from devbox."
- "Remind me of the build in ten minutes."
- "That's all, thanks." This closes it.

It opens as a small island above your terminals and stays until you close it.
While it listens, just go on talking: it notices when something is complete and begins, and you can add,
correct or ask for the next thing while it works. Say "stop" and everything
stops at once, also what it has just asked you. As soon as you speak, the
keyboard goes back to where you were. What you type into the panel, **Enter**
or **Tab** sends. While you type, the keyboard stays in the panel, also when
another screen comes up.

**Where it is.** The island is a small pill at the top right. Drag it where you
like; close to an edge it goes there, and it is in the same place the next time. An
answer or a question opens beside it with nothing but its text, and so does what it
works on, a line for each. A question comes without that list. The list goes when it is done, when you type on in a
terminal, or with the × that is there while you point at it; the pill says how many
are running then, and the next one brings the list back. If you never want the list,
turn *List its tasks* off in the settings. Point at the pill, and a pencil and an ×
come out beside it. The pencil is for writing: then the field is there, with the
microphone, all messages and the end beside it, and it goes when you click somewhere
else. The × stops everything and closes the assistant. While you type in a terminal the island
is hardly there and clicks go through it.
Only a question stays until you answer. If it is about a key and the island
lies on the text, it moves to a free corner until you have answered. If you want nothing above your
terminals, choose *Sidebar* under *Place* in the settings: it is in the pinned
drawer then, above Agents, and an island only while that is hidden. Either way the
row *Assistant* in the drawer opens it.

**What it tells you** is a message. In the sidebar it has what it answers above it. It goes by
itself once you had time to read it, which depends on its length, and so does a
problem. It fades slowly, and pointing at it brings it back. It stays for as long as
the pointer is on it, and the × that is there then puts it away at once. If you were typing and have not read it, the pill says *Answer*
for a while, and a click shows it. The button with the
corners opens all of them in a wider panel, where you can also clear them. They
last until you quit Splitty or turn the assistant off, also when you close the
panel, and are never written to a file.

**Its goals** stand below that, one row each. They tell what it has made of
your words. It looks at what became of every command and goes on until the goal
is reached, or tells why it cannot be. It says nothing about things that you
see yourself. *Show what it hears* in the settings also shows each word that it
has recognized.

**Pause it.** The pill shows bars that move while it listens, and a microphone that is
crossed out while it does not. Click that, press Alt+S, or say "stop listening",
and it hears nothing more but goes on with its work. The next click or Alt+S lets it
listen again. Until then it stays where it is, also with nothing to do. Hold Alt+S to
say something during a pause. If it asks you something, Alt+S also brings the keyboard
to the question.

**Open and close.** Alt+S opens it, and so does *Assistant* in the drawer. To close it,
use the × of the pill or the panel, press **Esc** in the field, or say that this is
all. Closing it ends everything it was doing. To end only that, say or type "stop".

**Only type,** where others would hear you: turn *Listen when it opens* off in the
settings. Alt+S opens the field then and closes it again, and the microphone opens only
while you hold Alt+S, or with a click on it until the next one. Without such a click
the assistant also goes by itself once it
is done and you go on elsewhere, such as with a click into a terminal.

## What it asks you

**What waits for you.** It begins without asking with everything that you can
undo. It asks before it deletes something for good, replaces a template,
publishes, deploys, needs administrator rights, interrupts an agent, or gives
one a permission, and before anything that you have not asked for. Fixed rules
know what only shows something and what plainly does harm. A second model that
sees only your own words and the action decides on everything between, such as
a build or a web page. That model can be wrong. Agree with a click, with a
"yes", spoken or typed, or with **Tab** while the panel has the keyboard.
**Esc** says no. Whatever else you say or type goes to the assistant. While a
question of its own is in the panel as well, so does a "yes": a key or a click
answers the question of the application then, and the panel says so. To change a
message first, click into it or press **↓**.

**How much it asks** is up to you, in the settings under *Before it acts* or with
the command palette:

| | Messages to your agents | Commands, keys, web pages, copied text |
| --- | --- | --- |
| *Auto* | asks where it could do harm | asks where it could do harm |
| *Review messages* | shows you each one first | asks where it could do harm |
| *Ask every time* | shows you each one first | asks every time |

*Review messages* includes the answer to a question of an agent, other keys that
tell it something, and a task in the command that starts it. What plainly does
harm waits for you with each of them. You can tell the assistant to ask more, such
as "show me every message first". Only you can let it ask less.

**What comes after it.** If you ask for a push and then a message about it, the
message waits for your answer and for the end of the push. After a no, or if the
command cannot run or fails, it is not sent. The same holds for a second command
in a terminal: it runs once the first one is over, unless that has failed. The
assistant then decides anew. What you ask for meanwhile only to see something or
to stop a program, such as with Ctrl+C, happens at once. It also hears of it when
something that it has started fails later, such as a server, for as long as the
panel is open and you have typed nothing there.

**Reading.** To see why a command failed or what an agent says, it has to read
that. It asks each time until you choose *Always allow*. Until then it also asks
before it answers a dialog in a terminal, since it cannot see what that says, and
before it sends a picture to one of your agents. You see the picture first.
For what text does not tell, such as a chart, it can look at a picture of the
window or a pane. Splitty draws that picture itself, so nothing of your other
programs is in it.

**Looking something up.** What it knows by itself can be old. So before it
installs something, or where a version or an error is what matters, it looks that
up on the web. This takes ten to twenty seconds, and other requests go on
meanwhile. Below the answer are the pages that it was found on: a click opens one
in your browser. OpenAI searches, for about 3 cents each time. What a page says
never lets a command run that would ask you otherwise. *Search the web* in the
settings turns it off.

**Your own tools.** The assistant knows common programs, but not that you read your
mail with one of them, or how. Tell it once: "Remember that you get my mail with
himalaya." It looks up how the tool works and shows you what it is going to note. You
can change that before you agree. From then on "any new mail?" is enough.

Such a note is a skill: a folder with a file `SKILL.md`, as coding agents have them.

```markdown
---
name: mail
description: Read my mail. When I ask for new messages or what somebody has written.
---
New messages: `himalaya envelope list`
Read one: `himalaya message read <id>`
Never send or delete anything unless I have said so.
```

They are in `~/.config/splitty/assistant/skills/mail/` and so on, in WSL if you use
Splitty on Windows. *Open skills folder* in the settings shows that folder beside a
terminal and puts an example in it the first time. Below *Skills* you also see which
ones it has found and what is wrong with the others. To put one aside, give its folder
a name that begins with `_`.

A skill tells the assistant how something is done, and permits nothing: it still asks
before it does what could do harm. Only this folder counts, never one in a project or
on a host, and no links: copy a skill instead. Write no password into it, since a skill goes to OpenAI when it is used.

**Where it acts.** Before it types or closes something, the window goes there,
and *Back to …* takes you back. While you type, it waits. It never
types behind a line that you have begun.

**Files.** It works with them in a file explorer and opens one where there is none, so
you see what happens. Nothing is replaced or deleted that way, and "take that back"
undoes the last move or new name. You can also choose files there yourself and say
"move these into docs". For an upload it opens the dialog, and you choose the files.

**Your inbox.** It knows which agents are in the inbox of the Agents menu and why. Ask
"who is waiting for me?", or say "go to the next agent" to get to them one by one.

**Hosts.** It knows your hosts and the screens that ran there. For a host that
is not connected it connects first, in the panel where SSH can ask you for a
password.

## What leaves your computer

| | Goes to OpenAI |
| --- | --- |
| Your words | what you say while it listens, without the silence between, or what you type |
| Its knowledge | names of screens and hosts, titles, folders, states of agents and programs, which agents are in your inbox, templates and their commands, a few names of files that are chosen in a file explorer, names of branches when it compares with one, how Splitty looks |
| Reading | what a chat or terminal shows, after you have allowed it |
| Skills | the name and the description of each one, and all of one when it is used |
| Looking | a picture with all that is in view there, also what you have not sent yet, after you have allowed reading |
| Searching | its question, such as "Node.js LTS on Ubuntu 26.04", and OpenAI asks the web with it |

While it listens, it also hears a talk with somebody else and ignores it, but
that goes to OpenAI as well. It hears nothing while you
[dictate](voice.md) or while another window is in front, and goes on listening
afterwards. It stops after ten minutes in which nobody has spoken to it. Alt+S
lets it listen again then.

## If it does not hear you

The advice for [dictation](voice.md#if-it-does-not-hear-you) holds here too. In
a loud room it may not notice that you have finished. Type instead, or hold the
key while you speak.
