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
When you work on a web page, show it to me with `splitty open http://localhost:PORT`
beside your terminal. For anything else, use your usual tools.
`splitty agent guide` explains the commands.
```

The guide comes with your installed version, so the last line saves you from
describing options that may change. It explains the commands and asks for
nothing by itself.

For a single task you need no file. Say it in the prompt:

> Read `splitty agent guide` and show me the page in Splitty.

## Examples

Take the lines that suit you.

**See a web page while it is made.** The pane reloads with the development
server, also from an SSH host. On Linux it has a button that opens the page in
your browser instead.

```markdown
When you work on a web page, show it to me with `splitty open http://localhost:PORT`.
```

**Approve a plan before the work starts.** The agent waits until you approve the
document or ask for changes, and gets your comments.

```markdown
Before a larger change, write a plan and let me review it with `splitty review PLAN.md`.
Start only once I have approved it.
```

**Get reports and pictures in view.**

```markdown
Show me reports, diagrams and screenshots with `splitty open FILE` instead of
only naming them.
```

**Keep a server where you can see it.** It runs in a tab of its own, and you can
read its output or stop it.

```markdown
Start development servers in a Splitty tab. Look for one that runs already before
you start another.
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
