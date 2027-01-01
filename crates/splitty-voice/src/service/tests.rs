use super::*;
use crate::testing::{key, Fake, KEY};
use serde_json::json;
use tokio::net::TcpListener;

#[test]
fn a_key_is_one_word_and_never_printed() {
    assert_eq!(Key::new(&format!(" {KEY}\n")).unwrap().expose(), KEY);
    for text in [
        "",
        "sk-short",
        "sk-test 0123456789abcdef",
        "sk-test-0123456789äöü",
    ] {
        assert_eq!(Key::new(text), None, "{text}");
    }
    assert!(!format!("{:?}", key()).contains("test"));
}

#[test]
fn what_the_service_says_is_one_line_without_the_key() {
    let quoted =
        json!({"message": format!("Wrong\nkey {KEY}, and sk-other-key-1 too"), "code": "x"});
    let failure = Failure::from_error(&quoted, &key()).to_string();
    assert_eq!(failure, "OpenAI: Wrong key …, and … too");
    let long = json!({"message": "ä".repeat(900)});
    let failure = Failure::from_error(&long, &key()).to_string();
    assert_eq!(failure.chars().count(), "OpenAI: ".len() + MAX_REASON + 1);
}

#[test]
fn a_status_tells_a_wrong_key_from_missing_credit() {
    let quota = r#"{"error":{"code":"insufficient_quota","message":"no"}}"#;
    let cases = [
        (401, "", Failure::Key),
        (429, quota, Failure::Credit),
        (429, "", Failure::Limit),
        (503, "", Failure::Unreachable),
    ];
    for (status, body, expected) in cases {
        assert_eq!(Failure::from_status(status, body, &key()), expected);
    }
    let model = r#"{"error":{"message":"no such model"}}"#;
    let failure = Failure::from_status(404, model, &key());
    assert_eq!(failure.to_string(), "OpenAI: no such model");
}

#[tokio::test]
async fn a_check_opens_a_session_with_the_key_and_closes_it() {
    let fake = Fake::start().await;
    let service = fake.service.clone();
    let checking = tokio::spawn(async move { check(service.clone(), key()).await });
    let mut session = fake.accept().await;
    assert_eq!(session.authorization, format!("Bearer {KEY}"));
    session.send(json!({"type": "session.created"})).await;
    assert_eq!(checking.await.unwrap(), Ok(()));
    assert_eq!(session.next().await, None);

    let service = fake.service.clone();
    let checking = tokio::spawn(async move { check(service.clone(), key()).await });
    fake.refuse(401, "{}").await;
    assert_eq!(checking.await.unwrap(), Err(Failure::Key));
}

#[tokio::test]
async fn what_waits_to_be_sent_goes_with_its_connection() {
    let fake = Fake::start().await;
    let key = key();
    let opening = Connection::open(&fake.service, TRANSCRIPTION, &key);
    let (connection, mut session) = tokio::join!(opening, fake.accept());
    let mut connection = connection.unwrap();
    connection.send(&json!({"type": "session.update"}));
    let (greeted, _) = tokio::join!(connection.until("session.updated"), session.greet());
    assert_eq!(greeted, Ok(()));
    // Nothing else runs on this thread until the test waits.
    for _ in 0..10 {
        connection.send(&json!({"type": "input_audio_buffer.append", "audio": "AA=="}));
    }
    connection.send(&json!({"type": "input_audio_buffer.commit"}));
    drop(connection);
    assert_eq!(session.next().await, None);
}

/// The certificate is made for this name, but nobody the system trusts says so.
#[tokio::test]
async fn nothing_is_sent_to_a_service_without_a_trusted_certificate() {
    use tokio::io::AsyncReadExt;
    use tokio_rustls::TlsAcceptor;
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let own_key = made.signing_key.serialize_der().try_into().unwrap();
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], own_key)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let service = Service {
        address: format!(
            "wss://localhost:{}/v1/realtime",
            listener.local_addr().unwrap().port()
        ),
        tls: None,
        meter: None,
        is_on_a_plan: false,
    };
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut read = Vec::new();
        if let Ok(mut stream) = TlsAcceptor::from(Arc::new(config)).accept(stream).await {
            let _ = stream.read_to_end(&mut read).await;
        }
        read
    });
    assert_eq!(
        check(service.clone(), key()).await,
        Err(Failure::Unreachable)
    );
    assert_eq!(server.await.unwrap(), b"");
}
