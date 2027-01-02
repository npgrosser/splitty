# Tell your agent when to use Splitty

An agent in a Splitty terminal keeps to its usual tools until you say otherwise.
You decide what it uses Splitty for, in your own words. Write it where your
agent reads its instructions:

| Agent | One project | All projects |
| --- | --- | --- |
| Codex | `AGENTS.md` | `~/.codex/AGENTS.md` |
| Claude Code | `CLAUDE.md` | `~/.claude/CLAUDE.md` |

Name the occasion and point to the guide, and say that everything else stays as it is:

```markdown
Show me reports, diagrams and screenshots in Splitty instead of only naming them.
Read `splitty agent guide` first. For anything else, use your usual tools.
```

`splitty agent guide` comes with your installed version. It tells the agent which
commands there are and how to use them well, so you need not describe either. It asks
for nothing by itself.

For a single task you need no file. Say it in the prompt:

> Read `splitty agent guide` and show me the page in Splitty.

## A frontend that is always in view

```markdown
When you work on the frontend, keep its page open in Splitty beside your terminal.
```

The guide describes the rest. The first session starts the dev server and opens the page.
Every later one finds both and leaves them as they are. A dev server that you have
started yourself is used as well.

Name the command and the address where the agent cannot know them, or where you want
them always the same:

```markdown
When you work on the frontend, keep its page open in Splitty beside your terminal.
The dev server is the job `frontend`, started with `npm run dev -- --port 5173`.
```

- The name is how an agent finds its server again. It is also the title of the
  tab. A second `splitty run` with the same name starts a second program, which is
  why the agent looks first.
- The page reloads with the dev server, also from an SSH host. Opening an address
  that the Screen shows already leads to the same pane.
- On Linux the pane has a button that opens the page in your browser instead.

## More examples

Take the lines that suit you.

**Approve a plan before the work starts.** The agent waits until you approve the
document or ask for changes, and gets your comments.

```markdown
Before a larger change, write a plan and let me review it with `splitty review PLAN.md`.
Start only once I have approved it.
```

**Look at the changes.**

```markdown
When you are done, open the changes of your branch with `splitty diff --branch`.
```

## As a skill

If you would rather not have a line in every session, save a skill in the
project. The agent then loads it only when you ask for Splitty:

```sh
dir=.agents/skills/splitty  # For Claude Code, use .claude/skills/splitty
mkdir -p "$dir" && (set -C && splitty agent skill > "$dir/SKILL.md")
```

## If nothing happens

- The agent has to run in a Splitty terminal. `echo $SPLITTY_PANE_ID` prints an
  ID there.
- A sandbox can keep an agent from reaching Splitty, with `Operation not permitted`.
  Codex then asks whether it may run the command outside. Allow `splitty` there.
- Instructions are read when a session starts. Begin a new one after a change.

More in [Files and editors](files-and-editors.md#view-files-in-splitty-splitty-open),
the [CLI reference](cli.md#commands-inside-a-pane) and
[Managed terminal jobs](cli-jobs.md).
