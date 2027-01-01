use super::*;
use base64::prelude::BASE64_STANDARD;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use serde_json::json;
use std::sync::Mutex as Shared;

/// Who signs in the tests. It is of no use anywhere else.
fn signer() -> RsaKeyPair {
    let text: String = include_str!("tests-signer.txt")
        .split_whitespace()
        .collect();
    RsaKeyPair::from_pkcs8(&BASE64_STANDARD.decode(text).unwrap()).unwrap()
}

type Form = Vec<(String, String)>;

/// A provider on this computer. It answers a form with what the test has for
/// it, and keeps the form.
struct Fake {
    provider: Provider,
    forms: Arc<Shared<Vec<(String, Form)>>>,
    answers: Arc<Shared<Vec<(u16, Value)>>>,
}

impl Fake {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let provider = Provider::local(listener.local_addr().unwrap().port());
        let forms = Arc::new(Shared::new(Vec::new()));
        let answers = Arc::new(Shared::new(Vec::<(u16, Value)>::new()));
        let (kept, next) = (forms.clone(), answers.clone());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (path, body) = read(&mut stream).await;
                let (status, answer) = if path == "/keys" {
                    let key = signer();
                    let parts: RsaPublicKeyComponents<Vec<u8>> = key.public().into();
                    let text = |bytes: &[u8]| BASE64_URL_SAFE_NO_PAD.encode(bytes);
                    let (n, e) = (text(&parts.n), text(&parts.e));
                    let other = json!({"kid": "other", "kty": "RSA", "n": "AQAB", "e": "AQAB"});
                    let key = json!({"kid": "k1", "kty": "RSA", "n": n, "e": e});
                    (200, json!({"keys": [other, key]}))
                } else {
                    let form = body.split('&').filter_map(field).collect();
                    kept.lock().unwrap().push((path, form));
                    next.lock().unwrap().remove(0)
                };
                let answer = answer.to_string();
                let head = format!(
                    "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    answer.len()
                );
                let _ = stream.write_all((head + &answer).as_bytes()).await;
            }
        });
        Self {
            provider,
            forms,
            answers,
        }
    }

    fn answers(&self, status: u16, answer: Value) {
        self.answers.lock().unwrap().push((status, answer));
    }

    fn forms(&self) -> Vec<(String, Form)> {
        std::mem::take(&mut self.forms.lock().unwrap())
    }

    /// What the provider says of the user for this attempt.
    fn identity(&self, address: &str, changes: &Value) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let mut claims = json!({
            "iss": self.provider.issuer, "aud": ["oaiapp_1"], "sub": "user-1",
            "email": "user@example.com", "exp": now.as_secs() + 600,
            "nonce": of(address, "nonce"),
        });
        for (name, value) in changes.as_object().unwrap() {
            claims[name] = value.clone();
        }
        signed(&json!({"alg": "RS256", "kid": "k1"}), &claims)
    }
}

fn signed(header: &Value, claims: &Value) -> String {
    let part = |value: &Value| BASE64_URL_SAFE_NO_PAD.encode(value.to_string());
    let text = format!("{}.{}", part(header), part(claims));
    let key = signer();
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        text.as_bytes(),
        &mut signature,
    )
    .unwrap();
    format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(signature))
}

async fn read(stream: &mut TcpStream) -> (String, String) {
    let (mut read, mut piece) = (Vec::new(), [0; 4096]);
    loop {
        let count = stream.read(&mut piece).await.unwrap_or_default();
        read.extend_from_slice(&piece[..count]);
        let text = String::from_utf8_lossy(&read).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            assert!(count > 0, "the request has ended too early");
            continue;
        };
        let mut lines = head.lines();
        let path = lines.next().unwrap().split(' ').nth(1).unwrap().to_owned();
        let length = lines.find_map(|line| {
            let (name, value) = line.split_once(": ")?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.parse::<usize>().unwrap())
        });
        if body.len() >= length.unwrap_or_default() {
            return (path, body.to_owned());
        }
    }
}

fn of(address: &str, name: &str) -> String {
    let (_, query) = address.split_once('?').unwrap();
    let mut fields = query.split('&').filter_map(field);
    fields
        .find_map(|(its, value)| (its == name).then_some(value))
        .unwrap_or_default()
}

/// The browser of the user comes back with this.
async fn returns(address: &str, query: &str) -> String {
    let back = of(address, "redirect_uri");
    let (status, body) = web::request(&format!("{back}?{query}"), None)
        .await
        .unwrap();
    format!("{status} {}", String::from_utf8(body).unwrap())
}

fn tokens(identity: &str) -> Value {
    json!({
        "id_token": identity, "access_token": "eyJ-the-first-token-of-an-hour",
        "refresh_token": "rt-1", "expires_in": 3600, "scope": RIGHTS,
    })
}

async fn signs_in(fake: &Fake) -> Account {
    let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
    fake.answers(200, tokens(&fake.identity(&address, &json!({}))));
    let state = of(&address, "state");
    returns(
        &address,
        &format!("code=c1&state={state}&client_id=oaiapp_1"),
    )
    .await;
    result.await.unwrap()
}

#[tokio::test]
async fn whoever_signs_in_is_known_from_then_on() {
    let fake = Fake::start().await;
    let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
    assert!(address.starts_with(&fake.provider.authorize));
    for (name, value) in [
        ("client_id", NEW),
        ("agent_name_hint", "Splitty"),
        ("scope", RIGHTS),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(of(&address, name), value);
    }
    assert!(of(&address, "redirect_uri").starts_with("http://127.0.0.1:"));
    let host = of(&address, "ext_agent_host_id");
    assert!(host.starts_with("urn:uuid:") && host.len() == 45, "{host}");

    // Somebody else on this computer finds the port.
    for query in [
        "code=c0&client_id=oaiapp_9",
        "code=c0&state=guess&client_id=oaiapp_9",
    ] {
        assert!(returns(&address, query).await.starts_with("404"));
    }
    assert!(fake.forms().is_empty());

    fake.answers(200, tokens(&fake.identity(&address, &json!({}))));
    let state = of(&address, "state");
    let page = returns(
        &address,
        &format!("code=c%2F1&state={state}&client_id=oaiapp_1"),
    )
    .await;
    assert!(
        page.starts_with("200") && page.contains("You are signed in."),
        "{page}"
    );
    let account = result.await.unwrap();
    assert!(account.is_signed_in());
    assert_eq!(account.email, "user@example.com");
    assert_eq!(format!("{account:?}"), "Account(…)");
    assert_eq!(
        Account::from_secret(&account.expose()),
        Some(account.clone())
    );
    let (path, form) = fake.forms().remove(0);
    let sent = |name: &str| {
        let mut form = form.iter();
        form.find_map(|(its, value)| (its == name).then(|| value.clone()))
    };
    assert_eq!(path, "/token");
    assert_eq!(sent("code").as_deref(), Some("c/1"));
    assert_eq!(sent("client_id").as_deref(), Some("oaiapp_1"));
    let proof = digest::digest(&digest::SHA256, sent("code_verifier").unwrap().as_bytes());
    assert_eq!(
        of(&address, "code_challenge"),
        BASE64_URL_SAFE_NO_PAD.encode(proof)
    );

    // The next time they are the same one, and nobody else can be.
    let known = account.signed_out();
    assert!(!known.is_signed_in());
    for (subject, expected) in [("user-1", Ok(())), ("user-2", Err(Problem::Another))] {
        let (address, result) = sign_in(fake.provider.clone(), Some(known.clone()))
            .await
            .unwrap();
        assert_eq!(of(&address, "client_id"), "oaiapp_1");
        assert_eq!(of(&address, "ext_agent_host_id"), host);
        assert_eq!(of(&address, "login_hint"), "user@example.com");
        assert_eq!(of(&address, "agent_name_hint"), "");
        fake.answers(
            200,
            tokens(&fake.identity(&address, &json!({"sub": subject}))),
        );
        let state = of(&address, "state");
        returns(&address, &format!("code=c2&state={state}")).await;
        assert_eq!(result.await.map(drop), expected);
    }
}

#[tokio::test]
async fn nothing_counts_that_openai_has_not_signed_for_this() {
    let fake = Fake::start().await;
    let wrong = [
        json!({"iss": "https://example.com"}),
        json!({"aud": "oaiapp_2"}),
        json!({"nonce": "another"}),
        json!({"exp": 1}),
    ];
    for changes in wrong {
        let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
        fake.answers(200, tokens(&fake.identity(&address, &changes)));
        let state = of(&address, "state");
        let query = format!("code=c1&state={state}&client_id=oaiapp_1");
        assert!(returns(&address, &query).await.starts_with("400"));
        assert_eq!(result.await, Err(Problem::Unverified), "{changes}");
    }
    // Changed after it was signed, or signed by nobody.
    for is_changed in [true, false] {
        let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
        let identity = fake.identity(&address, &json!({}));
        let other = fake.identity(&address, &json!({"sub": "user-9"}));
        let (signed_part, signature) = identity.rsplit_once('.').unwrap();
        let (other, _) = other.rsplit_once('.').unwrap();
        let claims = signed_part.split_once('.').unwrap().1;
        let none = BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"none","kid":"k1"}"#);
        let identity = match is_changed {
            true => format!("{other}.{signature}"),
            false => format!("{none}.{claims}."),
        };
        fake.answers(200, tokens(&identity));
        let state = of(&address, "state");
        returns(
            &address,
            &format!("code=c1&state={state}&client_id=oaiapp_1"),
        )
        .await;
        assert_eq!(result.await, Err(Problem::Unverified));
    }
}

#[tokio::test]
async fn a_user_can_sign_in_without_giving_their_plan() {
    let fake = Fake::start().await;
    let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
    let state = of(&address, "state");
    returns(&address, &format!("error=access_denied&state={state}")).await;
    assert_eq!(result.await, Err(Problem::Declined));
    assert!(fake.forms().is_empty());

    let (address, result) = sign_in(fake.provider.clone(), None).await.unwrap();
    let mut answer = tokens(&fake.identity(&address, &json!({})));
    answer["scope"] = json!("openid profile email");
    fake.answers(200, answer);
    let state = of(&address, "state");
    returns(
        &address,
        &format!("code=c1&state={state}&client_id=oaiapp_1"),
    )
    .await;
    assert_eq!(result.await, Err(Problem::Declined));
}

/// The store of the application. Another Splitty writes there as well.
fn keeps(mut wishes: UnboundedReceiver<Store>, kept: Arc<Shared<Account>>) {
    tokio::spawn(async move {
        while let Some(wish) = wishes.recv().await {
            match wish {
                Store::Read(answer) => {
                    let _ = answer.send(Some(kept.lock().unwrap().clone()));
                }
                Store::Write(account, done) => {
                    *kept.lock().unwrap() = account;
                    let _ = done.send(());
                }
            }
        }
    });
}

#[tokio::test]
async fn a_token_is_renewed_once_for_all_who_need_it() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let kept = Arc::new(Shared::new(account.clone()));
    let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone());
    keeps(wishes, kept.clone());
    let renewed = |token: &str, refresh: &str| json!({"access_token": token, "refresh_token": refresh, "expires_in": 3600});
    fake.answers(200, renewed("eyJ-the-second-token", "rt-2"));
    let (one, two) = tokio::join!(plan.access(), plan.access());
    assert_eq!(one.unwrap().expose(), "eyJ-the-second-token");
    assert_eq!(two.unwrap().expose(), "eyJ-the-second-token");
    let forms = fake.forms();
    assert_eq!(forms.len(), 1);
    assert!(forms[0]
        .1
        .contains(&("refresh_token".into(), "rt-1".into())));
    assert_eq!(kept.lock().unwrap().refresh.as_deref(), Some("rt-2"));

    // Another Splitty has a newer one by now.
    plan.is_refused().await;
    kept.lock().unwrap().refresh = Some("rt-3".into());
    fake.answers(200, renewed("eyJ-the-fourth-token", "rt-4"));
    plan.access().await.unwrap();
    assert!(fake.forms()[0]
        .1
        .contains(&("refresh_token".into(), "rt-3".into())));

    // A network that is away for a moment costs nobody their sign-in.
    plan.is_refused().await;
    fake.answers(503, json!({}));
    assert_eq!(plan.access().await, Err(Failure::Unreachable));
    assert!(kept.lock().unwrap().is_signed_in());

    // They have disconnected Splitty at OpenAI.
    fake.answers(400, json!({"error": "invalid_grant"}));
    assert_eq!(plan.access().await, Err(Failure::SignedOut));
    assert!(!kept.lock().unwrap().is_signed_in());
    fake.forms();
    assert_eq!(plan.access().await, Err(Failure::SignedOut));
    assert!(fake.forms().is_empty(), "nothing is left to ask with");
}

#[tokio::test]
async fn whoever_signs_out_is_signed_out_at_openai() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone());
    keeps(wishes, Arc::new(Shared::new(account)));
    fake.answers(200, json!({}));
    plan.sign_out().await.unwrap();
    let (path, form) = fake.forms().remove(0);
    assert_eq!(path, "/revoke");
    assert!(form.contains(&("token".into(), "rt-1".into())));
}
