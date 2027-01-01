use super::*;
use crate::testing::{key, Fake, Session};

fn heard(item: &str, words: &str) -> Value {
    json!({
        "type": "conversation.item.input_audio_transcription.delta",
        "item_id": item, "delta": words,
    })
}

fn written(item: &str, text: &str) -> Value {
    json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": item, "transcript": text,
    })
}

/// A piece of so many milliseconds that is over.
fn piece(milliseconds: usize) -> UnboundedReceiver<Sound> {
    let (sender, sound) = unbounded_channel();
    let samples = vec![1; pcm::samples(milliseconds)];
    sender.send(Sound::Samples(samples)).unwrap();
    sound
}

async fn begin() -> (Fake, Session, Scribe, Events) {
    let fake = Fake::start().await;
    let hints = Hints::new(&["de".into()], ["api".into()]);
    let (scribe, events) = Scribe::start(fake.service.clone(), key(), hints);
    let mut session = fake.accept().await;
    let settings = session.greet().await;
    let transcription = &settings["audio"]["input"]["transcription"];
    assert_eq!(transcription["keywords"], json!(["api"]));
    (fake, session, scribe, events)
}

#[tokio::test]
async fn pieces_become_text_in_their_order() {
    let (_fake, mut session, scribe, mut events) = begin().await;
    assert_eq!(session.place, "realtime?intent=transcription");
    let (speaks, sound) = unbounded_channel();
    scribe.hear(sound);
    let part = || Sound::Samples(vec![1; pcm::samples(200)]);
    speaks.send(part()).unwrap();
    session.expect("input_audio_buffer.append").await;
    session.send(heard("i1", "Öffne")).await;
    assert_eq!(events.next().await, Some(Event::Words("Öffne".into())));
    // The next one may begin before the first is written.
    speaks.send(part()).unwrap();
    drop(speaks);
    scribe.hear(piece(300));
    assert_eq!(session.recording().await.0, pcm::samples(200));
    assert_eq!(session.recording().await.0, pcm::samples(300));
    session.send(written("i2", "und htop")).await;
    session.send(written("i1", "Öffne api")).await;
    assert_eq!(events.next().await, Some(Event::Text("Öffne api".into())));
    assert_eq!(events.next().await, Some(Event::Text("und htop".into())));
}

/// The service confirms words late that have been there for long.
#[tokio::test]
async fn whole_sentences_are_told_before_their_text() {
    let (_fake, mut session, scribe, mut events) = begin().await;
    let (speaks, sound) = unbounded_channel();
    scribe.hear(sound);
    let samples = vec![1; pcm::samples(300)];
    speaks.send(Sound::Samples(samples)).unwrap();
    session.expect("input_audio_buffer.append").await;
    // Whoever has not stopped may go on.
    session.send(heard("i1", "Öffne api.")).await;
    let words = |text: &str| Some(Event::Words(text.into()));
    assert_eq!(events.next().await, words("Öffne api."));
    drop(speaks);
    session.recording().await;
    session.send(heard("i1", " Und frag Codex,")).await;
    assert_eq!(events.next().await, words("Öffne api. Und frag Codex,"));
    session.send(heard("i1", " wie weit er ist.")).await;
    let all = "Öffne api. Und frag Codex, wie weit er ist.";
    assert_eq!(events.next().await, words(all));
    assert_eq!(events.next().await, Some(Event::Said(all.into())));
    // What still comes is told alone, whatever has changed before it.
    session.send(heard("i1", " Danke")).await;
    assert_eq!(events.next().await, words("Danke"));
    session
        .send(written("i1", &format!("{} Danke.", all.to_uppercase())))
        .await;
    assert_eq!(events.next().await, Some(Event::Text("Danke.".into())));
    scribe.hear(piece(300));
    session.recording().await;
    session.send(heard("i2", "Mit htop")).await;
    assert_eq!(events.next().await, words("Mit htop"));
    session.send(written("i2", "Mit htop")).await;
    assert_eq!(events.next().await, Some(Event::Text("Mit htop".into())));
    // Nobody misses a confirmation that is lost.
    scribe.hear(piece(300));
    session.recording().await;
    session.send(heard("i3", "Stopp.")).await;
    assert_eq!(events.next().await, words("Stopp."));
    assert_eq!(events.next().await, Some(Event::Said("Stopp.".into())));
    drop(session);
    assert_eq!(events.next().await, Some(Event::Text(String::new())));
}

#[tokio::test]
async fn a_sound_too_short_for_the_service_is_no_text() {
    let (_fake, mut session, scribe, mut events) = begin().await;
    scribe.hear(piece(60));
    assert_eq!(events.next().await, Some(Event::Text(String::new())));
    session.expect("input_audio_buffer.append").await;
    session.expect("input_audio_buffer.clear").await;
}

#[tokio::test]
async fn a_piece_outlives_its_connection() {
    let (fake, mut session, scribe, mut events) = begin().await;
    scribe.hear(piece(300));
    session.recording().await;
    drop(session);
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(300));
    session.send(written("i1", "Zeig api")).await;
    assert_eq!(events.next().await, Some(Event::Text("Zeig api".into())));
}

#[tokio::test]
async fn a_service_that_says_nothing_is_reported_once() {
    let (fake, mut session, scribe, mut events) = begin().await;
    scribe.hear(piece(300));
    session.recording().await;
    let mut other = fake.accept().await;
    other.greet().await;
    other.recording().await;
    assert_eq!(events.next().await, Some(Event::Failed(Failure::Silent)));
    // Nothing is left of it, and the next piece is a new begin.
    scribe.hear(piece(300));
    let mut third = fake.accept().await;
    third.greet().await;
    third.recording().await;
    third.send(written("i1", "Hallo")).await;
    assert_eq!(events.next().await, Some(Event::Text("Hallo".into())));
}

#[tokio::test]
async fn new_names_are_expected_from_then_on() {
    let (_fake, mut session, scribe, _events) = begin().await;
    let hints = |name: &str| Hints::new(&["de".into()], [name.to_owned()]);
    scribe.expect(hints("api"));
    scribe.expect(hints("monitoring"));
    let update = session.expect("session.update").await;
    let transcription = &update["session"]["audio"]["input"]["transcription"];
    assert_eq!(transcription["keywords"], json!(["monitoring"]));
}
