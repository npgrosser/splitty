use super::*;
use crate::plan::Plan;
use crate::testing::{call, completed, incomplete, key, said, told, Fake, Session};

fn setup() -> Setup {
    Setup {
        instructions: "Act.".into(),
        calls: json!([{"type": "function", "name": "show"}]),
        is_fast: true,
    }
}

/// Screens with their panes, such as `s1 web` and `p1 htop`.
fn facts(lines: &[&str]) -> Vec<Fact> {
    let mut screen = None;
    let lines = lines.iter().map(|line| {
        let name = line.split(' ').next().unwrap().to_owned();
        let under = screen.clone().filter(|_| name.starts_with('p'));
        if name.starts_with('s') {
            screen = Some(name.clone());
        }
        let text = (*line).to_owned();
        Fact { name, under, text }
    });
    lines.collect()
}

async fn begin() -> (Fake, Session, Mind, Events) {
    let fake = Fake::start().await;
    let (mind, events) = Mind::start(fake.service.clone(), key(), setup());
    let mut session = fake.accept().await;
    let look = session.expect("response.create").await;
    assert_eq!(
        (&look["generate"], &look["input"]),
        (&json!(false), &json!([]))
    );
    session.send(completed("first", 0)).await;
    (fake, session, mind, events)
}

async fn nothing_goes_out(session: &mut Session) {
    let next = tokio::time::timeout(Duration::from_millis(300), session.next()).await;
    assert!(next.is_err(), "{next:?}");
}

/// The next event besides the ends of responses.
async fn next(events: &mut Events) -> Option<Event> {
    loop {
        match events.next().await {
            Some(Event::Answered(_)) => {}
            event => return event,
        }
    }
}

async fn next_call(events: &mut Events) -> Call {
    match next(events).await {
        Some(Event::Call(call)) => call,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn it_goes_on_until_nothing_is_left_to_do() {
    let (_fake, mut session, mind, mut events) = begin().await;
    assert_eq!(session.place, "responses");
    mind.say(
        facts(&["s1 web", "s2 api"]),
        "Öffne api mit htop".into(),
        Vec::new(),
    );
    let request = session.asked().await;
    assert_eq!(request["previous_response_id"], "first");
    assert_eq!(request["store"], false);
    assert_eq!(request["tools"], setup().calls);
    let workspace = "developer: <workspace>\ns1 web\ns2 api\n</workspace>";
    assert_eq!(told(&request), [workspace, "user: Öffne api mit htop"]);
    let calls = ["show", "run"].map(|name| call(name, name, &json!({"n": 1})));
    session.respond("r1", calls).await;
    let show = next_call(&mut events).await;
    assert_eq!((show.name.as_str(), show.heard), ("show", 1));
    assert_eq!((show.knew, mind.told()), (1, 1));
    assert_eq!(show.arguments, json!({"n": 1}));
    let run = next_call(&mut events).await;
    // One result alone waits for the other.
    mind.answer(
        show.id,
        facts(&["s1 web", "s2 api"]),
        "It shows.".into(),
        Then::Rests,
    );
    let now = facts(&["s1 web", "s2 api", "p1 htop"]);
    mind.answer(run.id, now.clone(), "It runs.".into(), Then::Looks);
    let request = session.asked().await;
    assert_eq!(request["previous_response_id"], "r1");
    let changes = "developer: <workspace_changes>\ns2 api\n  - p1 htop\n</workspace_changes>";
    assert_eq!(
        told(&request),
        ["show: It shows.", "run: It runs.", changes]
    );
    session
        .respond("r2", [call("c3", "done", &json!({}))])
        .await;
    let last = next_call(&mut events).await;
    assert_eq!((last.knew, mind.told()), (3, 3));
    mind.answer(last.id, now, "Noted.".into(), Then::Rests);
    assert_eq!(next(&mut events).await, Some(Event::Rests));
}

#[tokio::test]
async fn words_do_not_wait_for_a_call_that_takes_long() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Verbinde build".into(), Vec::new());
    session.asked().await;
    session
        .respond("r1", [call("c1", "connect", &json!({}))])
        .await;
    let connect = next_call(&mut events).await;
    mind.say(Vec::new(), "Und zeig mir web".into(), Vec::new());
    let request = session.asked().await;
    let under_way = format!("c1: {UNDER_WAY}");
    assert_eq!(
        told(&request),
        [under_way.as_str(), "user: Und zeig mir web"]
    );
    session.respond("r2", []).await;
    assert_eq!(next(&mut events).await, Some(Event::Rests));
    mind.answer(
        connect.id,
        Vec::new(),
        "It is connected.".into(),
        Then::Looks,
    );
    let request = session.asked().await;
    let news = "developer: [Splitty] What became of `connect`: It is connected.";
    assert_eq!(told(&request), [news]);
}

/// Screens that are shown one after the other take their time, and nobody has
/// to look at each of them.
#[tokio::test]
async fn what_went_well_waits_until_every_call_has_its_result() {
    let (_fake, mut session, mind, mut events) = begin().await;
    for (last, goes_on) in [(Then::GoesOn, true), (Then::HasAll, false)] {
        mind.say(Vec::new(), "Zeig mir alle".into(), Vec::new());
        session.asked().await;
        let calls = ["c1", "c2", "c3"].map(|id| call(id, "show", &json!({})));
        session.respond("r1", calls).await;
        let mut shows = Vec::new();
        for _ in 0..3 {
            shows.push(next_call(&mut events).await.id);
        }
        let answer = |id: &String, then| {
            mind.answer(id.clone(), Vec::new(), "It is in view.".into(), then);
        };
        answer(&shows[0], Then::GoesOn);
        // The words let it go on, and not what comes of the calls meanwhile.
        mind.say(Vec::new(), "Schön.".into(), Vec::new());
        let request = session.asked().await;
        assert_eq!(told(&request).len(), 4, "{request}");
        session.respond("r2", []).await;
        assert_eq!(next(&mut events).await, Some(Event::Rests));
        answer(&shows[1], Then::GoesOn);
        assert_eq!(next(&mut events).await, Some(Event::Rests));
        nothing_goes_out(&mut session).await;
        answer(&shows[2], last);
        if goes_on {
            assert_eq!(told(&session.asked().await).len(), 2);
            session.respond("r3", []).await;
            assert_eq!(next(&mut events).await, Some(Event::Rests));
        }
        nothing_goes_out(&mut session).await;
    }
}

#[tokio::test]
async fn news_that_nobody_has_to_act_on_waits_for_the_next_words() {
    let (_fake, mut session, mind, _events) = begin().await;
    mind.tell(Vec::new(), "The user has said no.".into(), false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    mind.say(Vec::new(), "Nenn ihn Monitor".into(), Vec::new());
    let request = session.asked().await;
    let parts = ["developer: The user has said no.", "user: Nenn ihn Monitor"];
    assert_eq!(told(&request), parts);
}

#[tokio::test]
async fn what_was_decided_before_the_last_words_is_marked() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Schließ web".into(), Vec::new());
    session.asked().await;
    mind.say(Vec::new(), "Nein, api".into(), Vec::new());
    // The mind has them once it takes the next order.
    tokio::time::sleep(Duration::from_millis(50)).await;
    session
        .respond("r1", [call("c1", "close", &json!({}))])
        .await;
    let close = next_call(&mut events).await;
    assert_eq!((close.heard, close.knew, mind.told()), (1, 1, 2));
    mind.answer(close.id, Vec::new(), "Not done yet.".into(), Then::Rests);
    let request = session.asked().await;
    assert_eq!(told(&request), ["c1: Not done yet.", "user: Nein, api"]);
}

/// Its first call is not all that it has to say.
#[tokio::test]
async fn words_are_answered_with_the_end_of_a_response() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Zeig mir web".into(), Vec::new());
    session.asked().await;
    session.send(call("c1", "show", &json!({}))).await;
    // The first look at the instructions knows no words.
    assert_eq!(events.next().await, Some(Event::Answered(0)));
    assert!(matches!(events.next().await, Some(Event::Call(_))));
    // What is said now is not what this response answers.
    mind.say(Vec::new(), "Und api".into(), Vec::new());
    tokio::time::sleep(Duration::from_millis(50)).await;
    session.respond("r1", []).await;
    assert_eq!(events.next().await, Some(Event::Answered(1)));
    session.asked().await;
    session.respond("r2", []).await;
    assert_eq!(events.next().await, Some(Event::Answered(2)));
}

/// The model hears of it in one request with the words, whether it has been told
/// before that the call takes a while or not.
#[tokio::test]
async fn what_had_not_begun_is_undone_with_the_next_words() {
    for is_late in [false, true] {
        let (_fake, mut session, mind, mut events) = begin().await;
        mind.say(Vec::new(), "Sag ihm Bescheid".into(), Vec::new());
        session.asked().await;
        session
            .respond("r1", [call("c1", "message", &json!({}))])
            .await;
        let message = next_call(&mut events).await;
        if is_late {
            mind.say(Vec::new(), "Schön.".into(), Vec::new());
            session.asked().await;
            session.respond("r2", []).await;
            assert_eq!(next(&mut events).await, Some(Event::Rests));
        }
        mind.say(Vec::new(), "Nein, warte".into(), vec![message.id]);
        let undone = match is_late {
            false => format!("c1: {OVERTAKEN}"),
            true => format!("developer: [Splitty] What became of `message`: {OVERTAKEN}"),
        };
        let told = told(&session.asked().await);
        assert_eq!(told, [undone.as_str(), "user: Nein, warte"]);
    }
}

#[tokio::test]
async fn after_a_stop_nothing_is_wanted_any_more() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Öffne fünf Screens".into(), Vec::new());
    session.asked().await;
    session.send(call("c1", "open", &json!({}))).await;
    next_call(&mut events).await;
    mind.stop();
    mind.say(Vec::new(), "Stopp".into(), Vec::new());
    tokio::time::sleep(Duration::from_millis(50)).await;
    session
        .respond("r1", [call("c2", "open", &json!({}))])
        .await;
    let request = session.asked().await;
    let stopped = |id: &str| format!("{id}: {STOPPED}");
    assert_eq!(
        told(&request),
        [stopped("c1"), stopped("c2"), "user: Stopp".into()]
    );
    session.respond("r2", []).await;
    assert_eq!(next(&mut events).await, Some(Event::Rests));
}

#[tokio::test]
async fn a_new_connection_knows_what_was_said() {
    let (fake, mut session, mind, mut events) = begin().await;
    mind.say(facts(&["s1 web"]), "Zeig web".into(), Vec::new());
    session.asked().await;
    session
        .respond("r1", [call("c1", "show", &json!({}))])
        .await;
    let show = next_call(&mut events).await;
    mind.answer(show.id, facts(&["s1 web"]), "It shows.".into(), Then::Rests);
    assert_eq!(next(&mut events).await, Some(Event::Rests));
    mind.say(facts(&["s1 web"]), "Und jetzt htop".into(), Vec::new());
    session.asked().await;
    drop(session);
    let mut session = fake.accept().await;
    let request = session.asked().await;
    assert_eq!(request["previous_response_id"], Value::Null);
    let all = [
        "developer: <workspace>\ns1 web\n</workspace>",
        "user: Zeig web",
        "call show",
        "c1: It shows.",
        "user: Und jetzt htop",
    ];
    assert_eq!(told(&request), all);
    session.respond("r2", []).await;
    assert_eq!(next(&mut events).await, Some(Event::Rests));
}

/// What has come of a response counts, and the model says the rest of it. Until
/// then it has not answered.
#[tokio::test]
async fn a_response_that_was_cut_off_goes_on() {
    for loses_connection in [true, false] {
        let (fake, mut session, mind, mut events) = begin().await;
        mind.say(facts(&["s1 web"]), "Zeig web und api".into(), Vec::new());
        session.asked().await;
        session.send(call("c1", "show", &json!({}))).await;
        let show = next_call(&mut events).await;
        let session = match loses_connection {
            true => None,
            false => {
                session.send(incomplete()).await;
                Some(session)
            }
        };
        mind.answer(show.id, facts(&["s1 web"]), "It shows.".into(), Then::Rests);
        let goes_on = async {
            let mut session = match session {
                Some(session) => session,
                None => fake.accept().await,
            };
            let request = told(&session.asked().await);
            let all = ["user: Zeig web und api", "call show", "c1: It shows."];
            assert_eq!(request[1..], all);
            assert_eq!(events.0.try_recv().ok(), None);
            session.respond("r1", []).await;
            assert_eq!(events.next().await, Some(Event::Answered(1)));
        };
        let in_time = tokio::time::timeout(Duration::from_secs(5), goes_on).await;
        in_time.expect("the rest of the response");
    }
}

/// Where nothing has come of it, the words go out once more, and then the
/// application hears that they have no answer.
#[tokio::test]
async fn a_response_that_ends_too_early_begins_once_more() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Zeig web".into(), Vec::new());
    for _ in 0..2 {
        assert_eq!(told(&session.asked().await), ["user: Zeig web"]);
        session.send(incomplete()).await;
    }
    let failed = Failure::Other(CUT_OFF.into());
    assert_eq!(next(&mut events).await, Some(Event::Failed(failed)));
}

#[tokio::test]
async fn a_service_that_fails_twice_is_reported_and_no_result_is_lost() {
    let (fake, mut session, mind, mut events) = begin().await;
    mind.say(facts(&["s1 web"]), "Zeig web".into(), Vec::new());
    session.asked().await;
    session
        .respond("r1", [call("c1", "show", &json!({}))])
        .await;
    let show = next_call(&mut events).await;
    mind.answer(show.id, facts(&["s1 web"]), "It shows.".into(), Then::Looks);
    session.asked().await;
    drop(session);
    let mut session = fake.accept().await;
    session.asked().await;
    drop(session);
    let failed = Event::Failed(Failure::Unreachable);
    assert_eq!(next(&mut events).await, Some(failed));
    mind.say(facts(&["s1 web"]), "Nochmal".into(), Vec::new());
    let mut session = fake.accept().await;
    let request = told(&session.asked().await);
    assert_eq!(request.last().unwrap(), "user: Nochmal");
    assert_eq!(
        request.iter().filter(|it| **it == "c1: It shows.").count(),
        1
    );
}

#[tokio::test]
async fn a_key_that_counts_no_more_is_told_at_once() {
    let fake = Fake::start().await;
    let (_mind, mut events) = Mind::start(fake.service.clone(), key(), setup());
    fake.refuse(401, "{}").await;
    assert_eq!(next(&mut events).await, Some(Event::Failed(Failure::Key)));
}

#[test]
fn only_the_fast_one_costs_more() {
    for (is_fast, tier) in [(true, "priority"), (false, "default")] {
        let setup = Setup { is_fast, ..setup() };
        let question = Question {
            rules: "Judge.".into(),
            text: "push".into(),
            form: json!({"type": "object"}),
        };
        let checks = judging(Some("verdict-1"), &question, setup.tier());
        let works = Talk::new(setup).request(Vec::new());
        for request in [&checks, &works] {
            assert_eq!(request["service_tier"], tier);
            assert_eq!(request["model"], MODEL);
        }
    }
}

#[tokio::test]
async fn a_verdict_waits_for_nobody() {
    let (_fake, mut session, mind, mut events) = begin().await;
    mind.say(Vec::new(), "Sag ihm Bescheid".into(), Vec::new());
    session.asked().await;
    let question = |text: &str| Question {
        rules: "Judge.".into(),
        text: text.into(),
        form: json!({"type": "object"}),
    };
    mind.judge(1, question("push"));
    mind.judge(2, question("ls"));
    let (first, second) = (session.asked().await, session.asked().await);
    assert_eq!(first["instructions"], "Judge.");
    assert_eq!(first["text"]["format"]["schema"], json!({"type": "object"}));
    assert_ne!(first["stream_id"], second["stream_id"]);
    let on = |lane: &Value, mut event: Value| {
        event["stream_id"] = lane.clone();
        event
    };
    let effect = |effect: &str| json!({"effect": effect});
    let text =
        |of: &str| json!({"type": "response.output_text.done", "text": effect(of).to_string()});
    for event in [text("outside"), completed("v1", 10)] {
        session.send(on(&first["stream_id"], event)).await;
    }
    let answer = Some(effect("outside"));
    assert_eq!(next(&mut events).await, Some(Event::Verdict(1, answer)));
    // Whoever says nothing in time has said nothing.
    assert_eq!(next(&mut events).await, Some(Event::Verdict(2, None)));
    // What it says later is not about the questions that have come since.
    mind.judge(3, question("rm"));
    mind.judge(4, question("rm"));
    let (third, fourth) = (session.asked().await, session.asked().await);
    for lane in [&third["stream_id"], &fourth["stream_id"]] {
        assert_ne!(*lane, second["stream_id"]);
    }
    for (lane, of) in [(&second, "harmless"), (&fourth, "loses"), (&third, "loses")] {
        for event in [text(of), completed("v2", 10)] {
            session.send(on(&lane["stream_id"], event)).await;
        }
    }
    for number in [4, 3] {
        let answer = Some(effect("loses"));
        assert_eq!(
            next(&mut events).await,
            Some(Event::Verdict(number, answer))
        );
    }
    session.respond("r1", [said("Wem?")]).await;
    assert_eq!(next(&mut events).await, Some(Event::Said("Wem?".into())));
    assert_eq!(next(&mut events).await, Some(Event::Rests));
}

#[test]
fn only_what_has_changed_is_told_again() {
    let mut talk = Talk::new(setup());
    let mut tells = |lines: &[&str]| {
        talk.sees(facts(lines));
        talk.changes().unwrap_or_default()
    };
    let all = ["s1 web", "p1 a", "p2 b", "s2 api", "p3 c", "p4 d"];
    assert!(tells(&all).starts_with("<workspace>\ns1 web\n  - p1 a\n"));
    assert_eq!(tells(&all), "");
    let changed = ["s1 web", "p1 a", "s2 api", "p3 e", "p4 d"];
    assert_eq!(
        tells(&changed),
        "<workspace_changes>\ns2 api\n  - p3 e\nGone: p2\n</workspace_changes>"
    );
    assert!(tells(&["s7 new", "p9 x"]).starts_with("<workspace>\n"));
}

/// A result can wait for the next words of the user. By then what it tells of
/// can be over, and the model would take it for what is now.
#[test]
fn what_was_different_for_a_while_is_told() {
    let mut talk = Talk::new(setup());
    let before = ["s1 web", "p1 at its prompt", "p2 b", "s2 api", "p3 c"];
    let mut between = before.to_vec();
    between[1] = "p1 runs make";
    between.push("p4 new");
    talk.sees(facts(&before));
    assert!(talk.changes().is_some());
    talk.sees(facts(&between));
    talk.sees(facts(&before));
    let changes =
        "<workspace_changes>\ns1 web\n  - p1 at its prompt\nGone: p4\n</workspace_changes>";
    assert_eq!(talk.changes().as_deref(), Some(changes));
    assert_eq!(talk.changes(), None);
}

/// It is large, and the model has said what it saw.
#[test]
fn a_picture_is_seen_once() {
    let mut talk = Talk::new(setup());
    let picture = || Answer {
        text: "It looks like this.".into(),
        picture: Some(vec![1, 2, 3]),
    };
    let calls = ["c1", "c2"].map(|id| (id.to_owned(), "look".to_owned()));
    talk.open.extend(calls);
    talk.answer("c1", picture(), Then::Looks);
    talk.answer("c2", picture(), Then::Looks);
    talk.tell(&picture(), true);
    let request = talk.respond().unwrap();
    let image = json!({
        "type": "input_image",
        "image_url": "data:image/png;base64,AQID",
        "detail": "high",
    });
    let input = request["input"].as_array().unwrap();
    assert_eq!(input[0]["output"][1], image);
    assert_eq!(input[2]["content"][1], image);
    // A new connection does without it.
    talk.finish(None);
    talk.say("Und jetzt?");
    let request = talk.respond().unwrap();
    assert!(!request.to_string().contains("input_image"));
    assert_eq!(request["input"].as_array().unwrap().len(), 4);
}

#[test]
fn a_long_conversation_forgets_its_beginning() {
    let mut talk = Talk::new(setup());
    for n in 0..12 {
        talk.say(&format!("Wort {n}"));
        talk.respond().unwrap();
        let id = format!("c{n}");
        let item = json!({"type": "function_call", "call_id": id, "name": "show"});
        talk.response.as_mut().unwrap().calls.push(item);
        talk.open.insert(id.clone(), "show".into());
        talk.finish(Some(format!("r{n}")));
        talk.answer(&id, "It shows.".into(), Then::Rests);
    }
    talk.is_long = true;
    talk.facts = facts(&["s1 web"]);
    talk.say("Weiter");
    let request = talk.respond().unwrap();
    assert_eq!(request["previous_response_id"], Value::Null);
    let told = told(&request);
    assert_eq!(told[0], "user: Wort 4");
    assert_eq!(told[told.len() - 3], "c11: It shows.");
    assert!(told[told.len() - 2].starts_with("developer: <workspace>"));
    assert_eq!(told[told.len() - 1], "user: Weiter");
}

#[test]
fn a_model_that_runs_in_circles_is_stopped() {
    let mut talk = Talk::new(setup());
    talk.say("Los");
    let mut steps = 0;
    while talk.respond().is_some() {
        talk.finish(Some("r".into()));
        talk.tell(&"Weiter".into(), true);
        steps += 1;
    }
    assert_eq!(steps, MOST_STEPS);
    talk.say("Nochmal");
    assert!(talk.respond().is_some());
}

/// A search has a connection of its own, and what it finds comes without the
/// marks that the service puts into it.
#[tokio::test]
async fn a_search_waits_for_nobody_either() {
    let (fake, mut session, mind, mut events) = begin().await;
    let search = |text: &str| Search {
        rules: "Look it up.".into(),
        text: text.into(),
    };
    mind.say(Vec::new(), "Installier rg".into(), Vec::new());
    session.asked().await;
    mind.search(1, search("ripgrep"));
    let mut pages = fake.accept().await;
    let asked = pages.asked().await;
    assert_eq!(asked["instructions"], "Look it up.");
    assert_eq!(asked["tools"][0]["type"], "web_search");
    let text = "It is 16.0.0 [LTS]. ([github.com](https://github.com/a/b?utm_source=openai))";
    let link = |url: &str| json!({"type": "url_citation", "url": url});
    let links = [
        link("https://github.com/a/b?utm_source=openai"),
        link("https://github.com/a/b"),
        link("https://a.test/?x=1&utm_source=openai"),
    ];
    let output = json!([
        {"type": "web_search_call"},
        {"type": "message", "content": [{"text": text, "annotations": links}]},
    ]);
    let completed = json!({"type": "response.completed", "response": {"output": output}});
    pages.send(completed).await;
    let found = Found {
        text: "It is 16.0.0 [LTS]. (github.com)".into(),
        links: vec![
            "https://github.com/a/b".into(),
            "https://a.test/?x=1".into(),
        ],
    };
    assert_eq!(next(&mut events).await, Some(Event::Found(1, Some(found))));
    // Nothing comes of one that is refused.
    mind.search(2, search("jq"));
    let mut pages = fake.accept().await;
    pages.asked().await;
    pages.send(json!({"type": "error", "error": {}})).await;
    assert_eq!(next(&mut events).await, Some(Event::Found(2, None)));
    // What the model only remembers is nothing from the web.
    mind.search(3, search("fd"));
    let mut pages = fake.accept().await;
    pages.asked().await;
    let output = json!([{"type": "message", "content": [{"text": "It is 9."}]}]);
    let completed = json!({"type": "response.completed", "response": {"output": output}});
    pages.send(completed).await;
    assert_eq!(next(&mut events).await, Some(Event::Found(3, None)));
    // One that nobody waits for any more does not go out.
    let mut open = Vec::new();
    for number in 4..7 {
        mind.search(number, search("bat"));
        open.push(fake.accept().await);
    }
    mind.search(7, search("secret"));
    mind.leave(7);
    mind.leave(4);
    mind.search(8, search("eza"));
    let mut pages = fake.accept().await;
    assert_eq!(pages.asked().await["input"][0]["content"], "eza");
    // The model goes on meanwhile.
    session.respond("r1", [said("Gleich.")]).await;
    assert_eq!(next(&mut events).await, Some(Event::Said("Gleich.".into())));
}

/// A plan refuses lanes, so that a verdict has a connection of its own. It is
/// there before the first question and stays for the next one.
#[tokio::test]
async fn a_plan_pays_without_lanes_and_limits() {
    const TOKEN: &str = "eyJ-a-token-for-an-hour";
    let fake = Fake::start().await;
    let (usage, mut used) = unbounded_channel();
    let service = fake.service.clone().metered(Item::Tasks, usage);
    let (mind, mut events) = Mind::start(service, Payer::Plan(Plan::ready(TOKEN)), setup());
    let (mut first, mut second) = (fake.accept().await, fake.accept().await);
    for session in [&first, &second] {
        assert_eq!(session.authorization, format!("Bearer {TOKEN}"));
        assert_eq!(session.place, "responses");
    }
    // Either can be the one that was opened sooner.
    let look = tokio::select! {
        look = first.next() => look,
        look = second.next() => {
            std::mem::swap(&mut first, &mut second);
            look
        }
    };
    let (mut works, mut judge) = (first, second);
    let look = look.unwrap();
    assert_eq!(look["generate"], false);
    works.send(completed("first", 0)).await;
    mind.say(Vec::new(), "Schieb das hoch".into(), Vec::new());
    let request = works.asked().await;
    for number in [1, 2] {
        mind.judge(
            number,
            Question {
                rules: "Judge.".into(),
                text: format!("push {number}"),
                form: json!({"type": "object"}),
            },
        );
        let question = judge.next().await.unwrap();
        assert_eq!(question["input"][0]["content"], format!("push {number}"));
        for request in [&look, &request, &question] {
            assert_eq!(request["stream_id"], Value::Null, "{request}");
        }
        let verdict = json!({"effect": "outside"});
        let text = json!({"type": "response.output_text.done", "text": verdict.to_string()});
        judge.send(text).await;
        let mut done = completed("v", 900);
        done["response"]["model"] = json!(MODEL);
        done["response"]["usage"]["output_tokens"] = json!(20);
        judge.send(done).await;
        let answer = loop {
            match events.next().await.unwrap() {
                Event::Answered(_) => {}
                other => break other,
            }
        };
        assert_eq!(answer, Event::Verdict(number, Some(verdict)));
    }
    let usage = loop {
        let usage = used.recv().await.unwrap();
        if usage.item == Item::Checks {
            break usage;
        }
    };
    assert_eq!(usage.tier, "plan", "it costs the user nothing more");

    let search = Search {
        rules: "Search.".into(),
        text: "Node.js".into(),
    };
    mind.search(1, search);
    let mut web = fake.accept().await;
    let request = web.next().await.unwrap();
    assert_eq!(request["tools"][0]["type"], "web_search");
    assert!(request.get("max_output_tokens").is_none() && request.get("max_tool_calls").is_none());

    // Nobody goes on at the expense of the user's key, or asks again.
    let code = "subscription_sharing_usage_limit_exceeded";
    works
        .send(json!({"type": "response.failed", "response": {"error": {"code": code}}}))
        .await;
    let failed = loop {
        if let Event::Failed(failure) = events.next().await.unwrap() {
            break failure;
        }
    };
    assert_eq!(failed, Failure::PlanUsedUp);
    assert!(failed.is_about_the_key());
}
