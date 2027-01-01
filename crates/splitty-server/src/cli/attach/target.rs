//! Which session `splitty attach` shows: one named by a pane or session id, or
//! by a unique prefix of either, or one picked from a numbered list of the
//! panes of all servers.

use serde_json::Value;

use crate::cli::CliError;

/// A target shorter than this must match an id exactly. Ids are UUIDs, so four
/// characters are short to type and rarely ambiguous within one workspace.
const MIN_PREFIX: usize = 4;

/// Which server has a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Daemon,
    /// A session keeper that no daemon controls.
    Keeper,
    /// The desktop app of this instance, which is open here.
    Desktop(String),
}

/// A session and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    pub place: Place,
    pub session_id: String,
}

/// A pane bound to a session, as the workspace lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pane {
    pub id: String,
    pub session_id: String,
    pub screen: String,
    pub title: String,
    pub cwd: String,
    pub place: Place,
}

impl Pane {
    pub fn chosen(&self) -> Chosen {
        Chosen {
            place: self.place.clone(),
            session_id: self.session_id.clone(),
        }
    }
}

/// The panes of `state` (`GET /api/mux/state`) that are bound to a session:
/// screen by screen in the workspace's order, each screen's panes in layout
/// order, its floating windows last.
pub fn panes(state: &Value, place: &Place) -> Vec<Pane> {
    let Some(screens) = state["screens"].as_object() else {
        return Vec::new();
    };
    let mut order: Vec<&str> = state["screenOrder"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| screens.contains_key(*id))
        .collect();
    let mut rest: Vec<&str> = screens
        .keys()
        .map(String::as_str)
        .filter(|id| !order.contains(id))
        .collect();
    rest.sort_unstable();
    order.extend(rest);

    let mut result = Vec::new();
    for screen in order.into_iter().filter_map(|id| screens.get(id)) {
        let name = text(&screen["name"]);
        let mut ids = Vec::new();
        layout_order(&screen["root"], &mut ids);
        for floating in screen["floating"].as_array().into_iter().flatten() {
            layout_order(&floating["root"], &mut ids);
        }
        let Some(panes) = screen["panes"].as_object() else {
            continue;
        };
        let mut others: Vec<&String> = panes.keys().filter(|id| !ids.contains(id)).collect();
        others.sort_unstable();
        ids.extend(others.into_iter().cloned());
        for id in ids {
            let pane = &panes[&id];
            let Some(session_id) = pane["sessionId"].as_str() else {
                continue;
            };
            result.push(Pane {
                session_id: session_id.to_owned(),
                screen: name.clone(),
                title: text(&pane["title"]),
                cwd: text(&pane["cwd"]),
                place: place.clone(),
                id,
            });
        }
    }
    result
}

fn layout_order(node: &Value, ids: &mut Vec<String>) {
    for id in node["paneIds"].as_array().into_iter().flatten() {
        if let Some(id) = id.as_str() {
            ids.push(id.to_owned());
        }
    }
    for child in node["children"].as_array().into_iter().flatten() {
        layout_order(child, ids);
    }
}

fn text(value: &Value) -> String {
    match value.as_str() {
        Some(text) if !text.is_empty() => text.to_owned(),
        _ => "-".to_owned(),
    }
}

/// The session `target` names: a pane or session id, a prefix of at least
/// four characters that matches one pane, or a full id that nobody lists (a
/// session without a pane), which the daemon then checks.
pub fn resolve(target: &str, panes: &[Pane]) -> Result<Chosen, CliError> {
    let exact = panes.iter();
    let exact = exact.filter(|p| p.id == target || p.session_id == target);
    let exact: Vec<&Pane> = exact.collect();
    // Two services may give the same id.
    if let Some(pane) = exact.first() {
        return match exact.iter().all(|other| other.chosen() == pane.chosen()) {
            true => Ok(pane.chosen()),
            false => Err(ambiguous(target, &exact)),
        };
    }
    if target.chars().count() < MIN_PREFIX {
        return Err(CliError::Failed(format!(
            "no pane or session is `{target}`; a prefix needs at least {MIN_PREFIX} characters"
        )));
    }
    let matches: Vec<&Pane> = panes
        .iter()
        .filter(|p| p.id.starts_with(target) || p.session_id.starts_with(target))
        .collect();
    match matches.as_slice() {
        [pane] => Ok(pane.chosen()),
        [] if looks_like_an_id(target) => Ok(Chosen {
            place: Place::Daemon,
            session_id: target.to_owned(),
        }),
        [] => Err(CliError::Failed(format!(
            "no pane or session matches `{target}`"
        ))),
        several => Err(ambiguous(target, several)),
    }
}

fn ambiguous(target: &str, panes: &[&Pane]) -> CliError {
    let table = table(panes.iter().copied(), false).concat();
    CliError::Failed(format!("`{target}` matches several panes:\n{table}"))
}

/// A full UUID, as the server generates ids.
fn looks_like_an_id(target: &str) -> bool {
    target.len() == 36 && target.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// The numbered list `splitty attach` shows without a target.
pub fn list(panes: &[Pane]) -> String {
    let mut out = String::new();
    let mut last = None;
    for (pane, row) in panes.iter().zip(table(panes.iter(), true)) {
        if matches!(pane.place, Place::Desktop(_)) && last != Some(&pane.place) {
            out.push_str("Open in Splitty:\n");
        }
        last = Some(&pane.place);
        out.push_str(&row);
    }
    out
}

/// The pane an answer to the list picks.
pub fn pick<'a>(answer: &str, panes: &'a [Pane]) -> Option<&'a Pane> {
    let number: usize = answer.trim().parse().ok()?;
    panes.get(number.checked_sub(1)?)
}

/// One line for each pane.
fn table<'a>(panes: impl Iterator<Item = &'a Pane>, numbered: bool) -> Vec<String> {
    let rows: Vec<[String; 5]> = panes
        .enumerate()
        .map(|(index, pane)| {
            [
                if numbered {
                    (index + 1).to_string()
                } else {
                    String::new()
                },
                crate::cli::display_cell(&pane.screen),
                crate::cli::display_cell(&pane.title),
                crate::cli::display_cell(&pane.cwd),
                crate::cli::display_cell(&pane.id.chars().take(8).collect::<String>()),
            ]
        })
        .collect();
    let mut widths = [0; 5];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut lines = Vec::with_capacity(rows.len());
    for row in rows {
        let mut line = String::from(" ");
        for (index, (cell, width)) in row.iter().zip(widths).enumerate() {
            if index == 0 && !numbered {
                continue;
            }
            let padding = width - cell.chars().count();
            if index == 0 {
                line.push_str(&" ".repeat(padding));
                line.push_str(cell);
            } else if index == row.len() - 1 {
                line.push_str(cell);
            } else {
                line.push_str(cell);
                line.push_str(&" ".repeat(padding));
            }
            line.push_str("  ");
        }
        lines.push(format!("{}\n", line.trim_end()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "3f9a1111-0000-4000-8000-000000000001";
    const B: &str = "3f9a2222-0000-4000-8000-000000000002";
    const C: &str = "c0de3333-0000-4000-8000-000000000003";

    #[test]
    fn listing_cells_cannot_emit_controls_or_hide_text() {
        let pane = Pane {
            id: "pane".into(),
            session_id: "sess".into(),
            screen: "Work\nInjected".into(),
            title: "title\u{1b}[2J\u{202e}".into(),
            cwd: "/work\u{009b}31m".into(),
            place: Place::Daemon,
        };
        let shown = list(&[pane]);
        assert_eq!(shown.lines().count(), 1);
        assert!(!shown.contains(['\u{1b}', '\u{009b}', '\u{202e}']));
        assert!(shown.contains("title�[2J�"));
    }

    fn state() -> Value {
        json!({
            "screenOrder": ["s2", "s1"],
            "screens": {
                "s1": {
                    "id": "s1", "name": "dev",
                    "root": {"type": "split", "children": [
                        {"type": "slot", "paneIds": [B]},
                        {"type": "slot", "paneIds": [A]},
                    ]},
                    "panes": {
                        A: {"id": A, "sessionId": "sess-a", "title": "claude", "cwd": "/code"},
                        B: {"id": B, "sessionId": "sess-b"},
                    },
                },
                "s2": {
                    "id": "s2",
                    "root": {"type": "slot", "paneIds": ["no-session"]},
                    "floating": [{"root": {"type": "slot", "paneIds": [C]}}],
                    "panes": {
                        "no-session": {"id": "no-session"},
                        C: {"id": C, "sessionId": "sess-c", "title": "build"},
                    },
                },
            },
        })
    }

    #[test]
    fn panes_follow_the_screen_order_and_the_layout() {
        let panes = panes(&state(), &Place::Daemon);
        let ids: Vec<&str> = panes.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [C, B, A]);
        assert_eq!(panes[0].screen, "-");
        assert_eq!(
            panes[2],
            Pane {
                id: A.into(),
                session_id: "sess-a".into(),
                screen: "dev".into(),
                title: "claude".into(),
                cwd: "/code".into(),
                place: Place::Daemon,
            }
        );
    }

    #[test]
    fn a_target_names_a_pane_or_session_by_id_or_unique_prefix() {
        let panes = panes(&state(), &Place::Daemon);
        let resolve = |target| resolve(target, &panes).expect(target).session_id;
        assert_eq!(resolve(A), "sess-a", "a pane id");
        assert_eq!(resolve("sess-c"), "sess-c", "a session id");
        assert_eq!(resolve("c0de"), "sess-c", "a prefix of a pane");
        assert_eq!(resolve("sess-b"), "sess-b");
        let full = "0a0b0c0d-0000-4000-8000-00000000000f";
        assert_eq!(resolve(full), full, "a session without a pane");
    }

    #[test]
    fn panes_of_an_open_desktop_have_a_heading_and_count_with_the_others() {
        let desktop = |digit: &str| Place::Desktop(digit.repeat(32));
        let mut all = panes(&state(), &Place::Daemon);
        for (index, place) in [(1, desktop("a")), (2, desktop("b"))] {
            all[index].place = place;
        }
        let shown = list(&all);
        let lines: Vec<_> = shown.lines().collect();
        assert!(lines[0].starts_with(" 1  -  "), "{shown}");
        assert_eq!([lines[1], lines[3]], ["Open in Splitty:"; 2], "{shown}");
        assert!(lines[2].starts_with(" 2  dev") && lines[4].starts_with(" 3  dev"));
        assert_eq!(pick("3", &all).map(Pane::chosen), Some(all[2].chosen()));
        assert_eq!(resolve("sess-a", &all).unwrap().place, desktop("b"));
        assert!(resolve("3f9a", &all).is_err(), "a prefix counts across all");
    }

    #[test]
    fn ambiguous_short_and_unknown_targets_fail() {
        let panes = panes(&state(), &Place::Daemon);
        let Err(CliError::Failed(message)) = resolve("3f9a", &panes) else {
            panic!("an ambiguous prefix must fail");
        };
        assert!(
            message.contains("3f9a1111") && message.contains("3f9a2222"),
            "{message}"
        );
        assert!(matches!(resolve("c0d", &panes), Err(CliError::Failed(_))));
        assert!(matches!(resolve("ffff", &panes), Err(CliError::Failed(_))));
    }

    #[test]
    fn the_list_is_numbered_and_an_answer_picks_a_pane() {
        let panes = panes(&state(), &Place::Daemon);
        let list = list(&panes);
        let lines: Vec<&str> = list.lines().collect();
        assert_eq!(lines.len(), 3, "{list}");
        assert!(
            lines[0].starts_with(" 1  -  ") && lines[0].ends_with("c0de3333"),
            "{list}"
        );
        assert!(lines[2].starts_with(" 3  dev  claude  /code"), "{list}");
        assert_eq!(pick(" 2\n", &panes).map(|p| p.id.as_str()), Some(B));
        assert!(pick("0", &panes).is_none());
        assert!(pick("4", &panes).is_none());
        assert!(pick("", &panes).is_none());
    }
}
