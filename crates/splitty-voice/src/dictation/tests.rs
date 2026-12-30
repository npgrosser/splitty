use super::*;
use crate::testing::{heard, key, transcript, Fake, KEY};

fn hints() -> Hints {
    Hints::new(&["de".into(), "en".into()], ["api".to_owned()])
}

/// A recording whose sound comes from the test.
fn record(fake: &Fake) -> (Dictation, Events, UnboundedSender<Sound>) {
    record_for(fake, LONGEST)
}

fn record_for(fake: &Fake, longest: Duration) -> (Dictation, Events, UnboundedSender<Sound>) {
    let (sender, sound) = unbounded_channel();
    let service = fake.service.clone();
    let (dictation, events) = Dictation::of(service, key(), hints(), sound, None, longest);
    (dictation, events, sender)
}

fn speak(sound: &UnboundedSender<Sound>, milliseconds: usize) {
    for _ in 0..milliseconds / 20 {
        sound
            .send(Sound::Samples(vec![900; pcm::samples(20)]))
            .unwrap();
    }
}

/// The next event that is no level.
async fn next(events: &mut Events) -> Option<Event> {
    loop {
        match events.next().await {
            Some(Event::Level(_)) => {}
            event => return event,
        }
    }
}

#[tokio::test]
async fn words_come_while_speaking_and_the_text_after_the_end() {
    let fake = Fake::start().await;
    let (dictation, mut events, sound) = record(&fake);
    // The user speaks before the service has even answered.
    speak(&sound, 400);
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    let mut session = fake.accept().await;
    assert_eq!(session.place, TRANSCRIPTION);
    assert_eq!(session.authorization, format!("Bearer {KEY}"));
    let settings = session.greet().await;
    let input = &settings["audio"]["input"];
    assert_eq!(input["turn_detection"], Value::Null);
    let expected = json!({"model": MODEL, "languages": ["de", "en"], "keywords": ["api"]});
    assert_eq!(input["transcription"], expected);
    session.send(heard("Der")).await;
    session.send(heard(" Dämon")).await;
    assert_eq!(next(&mut events).await, Some(Event::Words("Der".into())));
    let words = Some(Event::Words("Der Dämon".into()));
    assert_eq!(next(&mut events).await, words);
    speak(&sound, 600);
    dictation.finish();
    assert_eq!(next(&mut events).await, Some(Event::Over(None)));
    let (samples, _) = session.recording().await;
    assert_eq!(samples, pcm::samples(1000));
    session.send(transcript(" Der Daemon. ")).await;
    let text = Some(Event::Text("Der Daemon.".into()));
    assert_eq!(next(&mut events).await, text);
    assert_eq!(next(&mut events).await, None);
    assert_eq!(session.next().await, None, "the connection stays open");
}

/// Everything about the piece with this name, as the service tells it.
fn about(item: &str, mut event: Value) -> Value {
    event["item_id"] = json!(item);
    event
}

/// The service can lose the end of a long piece.
#[tokio::test]
async fn a_long_recording_goes_out_in_pieces() {
    let fake = Fake::start().await;
    let (dictation, mut events, sound) = record(&fake);
    // Nobody speaks here, so the first piece ends as soon as it may.
    speak(&sound, 15_500);
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(15_000));
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    session.send(about("one", heard("Eins"))).await;
    assert_eq!(next(&mut events).await, Some(Event::Words("Eins".into())));
    speak(&sound, 500);
    dictation.finish();
    assert_eq!(next(&mut events).await, Some(Event::Over(None)));
    assert_eq!(session.recording().await.0, pcm::samples(1000));
    session.send(about("two", heard("zwei"))).await;
    let words = |text: &str| Some(Event::Words(text.into()));
    assert_eq!(next(&mut events).await, words("Eins zwei"));
    // The text of the last piece may be there first.
    session.send(about("two", transcript("Zwei."))).await;
    session.send(about("one", transcript("Eins."))).await;
    let text = Some(Event::Text("Eins. Zwei.".into()));
    assert_eq!(next(&mut events).await, text);
}

#[test]
fn a_piece_ends_at_a_pause_and_the_sooner_the_longer_it_is() {
    let seconds = |seconds: usize| pcm::samples(seconds * 1000);
    assert!(!is_piece(seconds(14), 5000));
    assert!(!is_piece(seconds(15), 600));
    assert!(is_piece(seconds(15), 700));
    assert!(!is_piece(seconds(24), 300));
    assert!(is_piece(seconds(25), 300));
    assert!(!is_piece(seconds(200), 100));
}

#[tokio::test]
async fn what_breaks_while_speaking_is_sent_again_at_the_end() {
    let fake = Fake::start().await;
    let (dictation, mut events, sound) = record(&fake);
    speak(&sound, 500);
    let mut session = fake.accept().await;
    session.greet().await;
    session.send(heard("Der")).await;
    drop(session);
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    assert_eq!(next(&mut events).await, Some(Event::Words("Der".into())));
    let failed = Some(Event::Failed(Failure::Unreachable));
    assert_eq!(next(&mut events).await, failed);
    speak(&sound, 500);
    dictation.finish();
    assert_eq!(next(&mut events).await, Some(Event::Over(None)));
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(1000));
    // More than these words is on display already.
    session.send(heard("De")).await;
    session.send(transcript("Der Daemon.")).await;
    let text = Some(Event::Text("Der Daemon.".into()));
    assert_eq!(next(&mut events).await, text);
}

#[tokio::test]
async fn a_recording_waits_for_another_key_and_a_service_that_answers() {
    let fake = Fake::start().await;
    let (dictation, mut events, sound) = record(&fake);
    speak(&sound, 200);
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    dictation.finish();
    assert_eq!(next(&mut events).await, Some(Event::Over(None)));
    fake.refuse(401, "{}").await;
    let failed = Some(Event::Failed(Failure::Key));
    assert_eq!(next(&mut events).await, failed);
    let other = "sk-other-0123456789abcdef";
    dictation.retry(Key::new(other).unwrap());
    let mut session = fake.accept().await;
    assert_eq!(session.authorization, format!("Bearer {other}"));
    session.greet().await;
    session.recording().await;
    let failed = Some(Event::Failed(Failure::Silent));
    assert_eq!(next(&mut events).await, failed);
    dictation.retry(key());
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(200));
    session.send(transcript("Da.")).await;
    let text = Some(Event::Text("Da.".into()));
    assert_eq!(next(&mut events).await, text);
}

#[tokio::test]
async fn dropping_it_discards_the_recording() {
    let fake = Fake::start().await;
    let (dictation, _events, sound) = record(&fake);
    speak(&sound, 200);
    let mut session = fake.accept().await;
    session.greet().await;
    drop(dictation);
    while let Some(event) = session.next().await {
        assert_eq!(event["type"], "input_audio_buffer.append");
    }
    sound.closed().await;
}

#[tokio::test]
async fn a_forgotten_recording_ends_by_itself() {
    let fake = Fake::start().await;
    let (_dictation, mut events, sound) = record_for(&fake, Duration::from_millis(300));
    speak(&sound, 200);
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(200));
    session.send(transcript("Fertig.")).await;
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    let over = Some(Event::Over(Some(Ending::TooLong)));
    assert_eq!(next(&mut events).await, over);
    let text = Some(Event::Text("Fertig.".into()));
    assert_eq!(next(&mut events).await, text);
}

#[tokio::test]
async fn a_lost_microphone_ends_the_recording_with_what_it_has() {
    let fake = Fake::start().await;
    let (_dictation, mut events, sound) = record(&fake);
    speak(&sound, 300);
    sound.send(Sound::Ended(CaptureError::Lost)).unwrap();
    let mut session = fake.accept().await;
    session.greet().await;
    assert_eq!(session.recording().await.0, pcm::samples(300));
    session.send(transcript("Halb")).await;
    assert_eq!(next(&mut events).await, Some(Event::Listening));
    let over = Event::Over(Some(Ending::Microphone(CaptureError::Lost)));
    assert_eq!(next(&mut events).await, Some(over));
    assert_eq!(next(&mut events).await, Some(Event::Text("Halb".into())));
}

#[tokio::test]
async fn without_a_microphone_there_is_no_text_and_no_request() {
    let fake = Fake::start().await;
    // The service does not even answer yet, and nobody waits for that.
    let (_dictation, mut events, sound) = record(&fake);
    sound.send(Sound::Ended(CaptureError::Refused)).unwrap();
    let over = Event::Over(Some(Ending::Microphone(CaptureError::Refused)));
    assert_eq!(next(&mut events).await, Some(over));
    assert_eq!(next(&mut events).await, Some(Event::Text(String::new())));
    assert_eq!(next(&mut events).await, None);
}

#[test]
fn a_name_is_a_hint_only_as_the_service_takes_it() {
    let title = format!("fix <b>\r\nparser\u{1b}[0m {}", "x".repeat(200));
    let names = [title, "api".into(), "api".into(), " <> ".into(), "—".into()];
    let hints = Hints::new(&[], names);
    assert_eq!(hints.names.len(), 2);
    assert!(hints.names[0].starts_with("fix b parser [0m xxx"));
    assert_eq!(hints.names[0].chars().count(), 60);
    assert!(!hints.names[0].contains(['<', '>', '\n', '\r', '\u{1b}']));
    let many = Hints::new(&[], (0..300).map(|n| format!("screen {n}")));
    assert_eq!(many.names.len(), 100);
    assert_eq!(Hints::default().transcription(), json!({"model": MODEL}));
}
