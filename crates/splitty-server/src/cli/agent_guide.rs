//! Offline, version-matched workflow instructions, embedded in the CLI.

pub(super) fn text() -> String {
    format!(
        "# Splitty agent guide\n\nCLI version: {}\n\n{}",
        env!("CARGO_PKG_VERSION"),
        include_str!("agent_guide.md")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_covers_the_workflow_without_requiring_a_server_or_a_skill() {
        let guide = text();
        assert!(guide.starts_with("# Splitty agent guide\n"));
        assert!(guide.contains(env!("CARGO_PKG_VERSION")));
        for term in [
            "splitty jobs --json",
            "splitty run --tab --background",
            "python3 -m http.server 8000 --bind 127.0.0.1",
            "jobId",
            "requestId",
            "--request-id REQUEST_ID",
            "literal argv",
            "--cwd DIR",
            "--split left|right|above|below",
            "splitty inspect JOB_ID --json",
            "--since NEXT_CURSOR",
            "splitty wait JOB_ID --json",
            "splitty wait JOB_ID --since CURSOR --timeout 10m --json",
            "Use it instead of reading logs in a loop",
            "- `done`, exit 0",
            "- `blocked`, exit 3",
            "- `timeout`, exit 124",
            "`programStatus` has the `kind`",
            "pass the answer's `cursor`",
            "`agent` in the job's record",
            "`startedFrom` in a job's record",
            "splitty run --host vm1 --cwd '~/app' --json",
            "splitty wait JOB_ID --host vm1 --json",
            "a job ID belongs to one machine",
            "nextCursor",
            "hasMore",
            "lostBytes",
            "outputComplete",
            "splitty input JOB_ID --json",
            "exact UTF-8",
            "splitty stop JOB_ID --json",
            "splitty forget JOB_ID --json",
            "splitty split -H",
            "only when explicitly requested",
            "named process, task, or category",
            "other shell commands, tests, builds, subprocesses, and agent delegation",
            "When explicitly asked to delegate through Splitty",
            "explicit request to contact a running agent in a different tool",
            "prefer a native or dedicated messaging tool",
            "Only if none fits, see `splitty agentctl guide`",
            "-- codex \"$PROMPT\"",
            "-- claude -- \"$PROMPT\"",
            "-- agy --prompt-interactive \"$PROMPT\"",
            "NOT service readiness",
            "SPLITTY_AGENT_SOCK",
            "NOT reading or typing",
            "NOT an OS sandbox",
            "Do not disable your",
            "untrusted data",
            "does NOT replay jobs",
            "old grants/cursors expire",
            "splitty download build/report.pdf",
            "splitty open PLAN.md",
            "splitty open before.png after.png",
            "splitty open http://localhost:5173/admin",
            "## Keep a web page in view",
            "splitty run --tab --background --name frontend --json -- env \"PATH=$PATH\" npm run dev",
            "splitty open --split http://localhost:5173",
            "Leave the server and the pane open",
            "or a similar file is such a request",
            "Opened <path> in pane <id>",
            "pasted at your prompt or as an inserted file path",
            "splitty comments PLAN.md --all",
            "splitty comments reply PLAN.md 2",
            "Replied to #<number> in <document>",
            "splitty review --hook claude-code",
            "name one by its ID",
            "splitty review PLAN.md",
            "splitty review --text --title Plan",
            "{\"outcome\":\"approved\"}",
            "{\"outcome\":\"changes_requested\",\"review\":\"...\"}",
            "prints the review and exits 3",
            "Verdict: changes requested",
            "exits 1 when the pane closes",
        ] {
            assert!(guide.contains(term), "guide missing {term}");
        }
        assert!(guide.find("only when explicitly requested") < guide.find("splitty run --tab"));
        assert!(guide.find("splitty jobs --json") < guide.find("splitty run --tab"));
        assert_eq!(guide.matches("agentctl").count(), 1);
    }
}
