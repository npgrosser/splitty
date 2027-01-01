# Tell your agent when to use Splitty

An agent in a Splitty terminal keeps to its usual tools until you say otherwise.
You decide what it uses Splitty for, in your own words. Write it where your
agent reads its instructions:

| Agent | One project | All projects |
| --- | --- | --- |
| Codex | `AGENTS.md` | `~/.codex/AGENTS.md` |
| Claude Code | `CLAUDE.md` | `~/.claude/CLAUDE.md` |

Name the occasion and the command, and say that everything else stays as it is:

```markdown
Show me reports, diagrams and screenshots with `splitty open FILE` instead of only
naming them. For anything else, use your usual tools.
`splitty agent guide` explains the commands.
```

The guide comes with your installed version, so the last line saves you from
describing options that may change. It explains the commands and asks for
nothing by itself.

For a single task you need no file. Say it in the prompt:

> Read `splitty agent guide` and show me the page in Splitty.

## A frontend that is always in view

The first session starts the dev server and opens the page beside its terminal.
Every later one finds both and leaves them as they are.

```markdown
When you work on the frontend, keep its dev server running in Splitty and the page
open beside your terminal:

- Look in `splitty jobs --json` for a running job named `frontend`. Only if there is
  none, run `splitty run --tab --background --name frontend --json -- npm run dev`.
- Show the page with `splitty open --split http://localhost:5173`.
- Leave both open when you are done.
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
When you are done, open the changes with `splitty diff`.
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
