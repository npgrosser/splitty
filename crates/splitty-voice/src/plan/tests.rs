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

/// The browser of the user: what it asks for, and what it got here before.
struct Browser {
    /// The page at OpenAI that it was sent to.
    address: String,
    cookie: String,
}

async fn gets(address: &str, cookie: &str) -> String {
    let (place, path) = address["http://".len()..].split_once('/').unwrap();
    let mut stream = TcpStream::connect(place).await.unwrap();
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {place}\r\nCookie: {cookie}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer.trim_start_matches("HTTP/1.1 ").to_owned()
}

impl Browser {
    async fn opens(address: &str) -> Self {
        let answer = gets(address, "").await;
        let header = |name: &str| {
            let mut lines = answer.lines();
            let value = lines.find_map(|line| line.strip_prefix(name));
            value.unwrap_or_else(|| panic!("{answer}")).to_owned()
        };
        let cookie = header("Set-Cookie: ");
        assert!(cookie.contains("; HttpOnly; SameSite=Lax; "), "{cookie}");
        Self {
            address: header("Location: "),
            cookie: format!("other=1; {}", cookie.split(';').next().unwrap()),
        }
    }

    async fn returns(&self, query: &str) -> String {
        let back = of(&self.address, "redirect_uri");
        gets(&format!("{back}?{query}"), &self.cookie).await
    }

    /// With what OpenAI sends along.
    async fn is_back(&self, more: &str) -> String {
        let state = of(&self.address, "state");
        self.returns(&format!("code=c1&state={state}{more}")).await
    }
}

async fn begins(
    fake: &Fake,
    known: Option<Account>,
) -> (Browser, impl Future<Output = Result<Account, Problem>>) {
    let (address, result) = sign_in(fake.provider.clone(), known).await.unwrap();
    (Browser::opens(&address).await, result)
}

const ISSUED: &str = "&client_id=oaiapp_1";

fn tokens(identity: &str) -> Value {
    json!({
        "id_token": identity, "access_token": "eyJ-the-first-token-of-an-hour",
        "refresh_token": "rt-1", "expires_in": 3600, "scope": RIGHTS,
    })
}

async fn signs_in(fake: &Fake) -> Account {
    let (browser, result) = begins(fake, None).await;
    fake.answers(200, tokens(&fake.identity(&browser.address, &json!({}))));
    browser.is_back(ISSUED).await;
    result.await.unwrap()
}

#[tokio::test]
async fn whoever_signs_in_is_known_from_then_on() {
    let fake = Fake::start().await;
    let (browser, result) = begins(&fake, None).await;
    let address = &browser.address;
    assert!(address.starts_with(&fake.provider.authorize));
    for (name, value) in [
        ("client_id", NEW),
        ("agent_name_hint", "Splitty"),
        ("scope", RIGHTS),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(of(address, name), value);
    }
    assert!(of(address, "redirect_uri").starts_with("http://127.0.0.1:"));
    let host = of(address, "ext_agent_host_id");
    assert!(host.starts_with("urn:uuid:") && host.len() == 45, "{host}");

    fake.answers(200, tokens(&fake.identity(address, &json!({}))));
    let state = of(address, "state");
    let query = format!("code=c%2F1&state={state}{ISSUED}");
    let page = browser.returns(&query).await;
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
        of(address, "code_challenge"),
        BASE64_URL_SAFE_NO_PAD.encode(proof)
    );

    // The next time they are the same one, and nobody else can be.
    let known = account.signed_out();
    assert!(!known.is_signed_in() && known.is_known());
    for (subject, expected) in [("user-1", Ok(())), ("user-2", Err(Problem::Another))] {
        let (browser, result) = begins(&fake, Some(known.clone())).await;
        let address = &browser.address;
        assert_eq!(of(address, "client_id"), "oaiapp_1");
        assert_eq!(of(address, "ext_agent_host_id"), host);
        assert_eq!(of(address, "login_hint"), "user@example.com");
        assert_eq!(of(address, "agent_name_hint"), "");
        let identity = fake.identity(address, &json!({"sub": subject}));
        fake.answers(200, tokens(&identity));
        browser.is_back("").await;
        assert_eq!(result.await.map(drop), expected);
    }

    // Unless they say that it is somebody else, on the same computer.
    let (browser, result) = begins(&fake, Some(known.of_nobody())).await;
    let address = &browser.address;
    assert_eq!(of(address, "client_id"), NEW);
    assert_eq!(of(address, "ext_agent_host_id"), host);
    assert_eq!(of(address, "login_hint"), "");
    let identity = json!({"sub": "user-2", "aud": "oaiapp_2"});
    fake.answers(200, tokens(&fake.identity(address, &identity)));
    browser.is_back("&client_id=oaiapp_2").await;
    assert_eq!(result.await.unwrap().subject, "user-2");
}

/// Other programs on this computer find the port, and may know the address
/// that the browser was started with.
#[tokio::test]
async fn only_the_browser_that_began_goes_on() {
    let fake = Fake::start().await;
    let (opens, result) = sign_in(fake.provider.clone(), None).await.unwrap();
    assert!(!opens.contains("state") && !opens.contains("code_challenge"));
    let (place, _) = opens.split_once("/start/").unwrap();
    // These say nothing, as the second line of some browsers.
    let mut silent = Vec::new();
    for _ in 0..8 {
        let place = place.trim_start_matches("http://");
        silent.push(TcpStream::connect(place).await.unwrap());
    }
    let goes_on = async {
        assert!(gets(&format!("{place}/start/guess"), "")
            .await
            .starts_with("404"));
        let browser = Browser::opens(&opens).await;
        assert!(gets(&opens, "").await.starts_with("404"), "only once");
        for query in ["code=c0", "code=c0&state=guess"] {
            let answer = browser.returns(&format!("{query}{ISSUED}")).await;
            assert!(answer.starts_with("404"), "{answer}");
        }
        let (address, cookie) = (browser.address.clone(), format!("{COOKIE}=guess"));
        let other = Browser { address, cookie };
        let state = of(&other.address, "state");
        for query in ["error=access_denied", "code=c0"] {
            let answer = other.returns(&format!("{query}&state={state}")).await;
            assert!(answer.starts_with("403"), "{answer}");
        }
        assert!(fake.forms().is_empty());
        fake.answers(200, tokens(&fake.identity(&browser.address, &json!({}))));
        assert!(browser.is_back(ISSUED).await.starts_with("200"));
        result.await.unwrap();
    };
    let in_time = tokio::time::timeout(Duration::from_secs(4), goes_on).await;
    in_time.expect("nobody holds the browser up");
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
        let (browser, result) = begins(&fake, None).await;
        fake.answers(200, tokens(&fake.identity(&browser.address, &changes)));
        assert!(browser.is_back(ISSUED).await.starts_with("400"));
        assert_eq!(result.await, Err(Problem::Unverified), "{changes}");
    }
    // Changed after it was signed, or signed by nobody.
    for is_changed in [true, false] {
        let (browser, result) = begins(&fake, None).await;
        let identity = fake.identity(&browser.address, &json!({}));
        let other = fake.identity(&browser.address, &json!({"sub": "user-9"}));
        let (signed_part, signature) = identity.rsplit_once('.').unwrap();
        let (other, _) = other.rsplit_once('.').unwrap();
        let claims = signed_part.split_once('.').unwrap().1;
        let none = BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"none","kid":"k1"}"#);
        let identity = match is_changed {
            true => format!("{other}.{signature}"),
            false => format!("{none}.{claims}."),
        };
        fake.answers(200, tokens(&identity));
        browser.is_back(ISSUED).await;
        assert_eq!(result.await, Err(Problem::Unverified));
    }
}

#[tokio::test]
async fn a_user_can_sign_in_without_giving_their_plan() {
    let fake = Fake::start().await;
    let (browser, result) = begins(&fake, None).await;
    let state = of(&browser.address, "state");
    let query = format!("error=access_denied&state={state}");
    browser.returns(&query).await;
    assert_eq!(result.await, Err(Problem::Declined));
    assert!(fake.forms().is_empty());

    let (browser, result) = begins(&fake, None).await;
    let mut answer = tokens(&fake.identity(&browser.address, &json!({})));
    answer["scope"] = json!("openid profile email");
    fake.answers(200, answer);
    browser.is_back(ISSUED).await;
    assert_eq!(result.await, Err(Problem::Declined));
}

/// The store of the application. Another Splitty writes there as well.
fn keeps(mut wishes: UnboundedReceiver<Store>, kept: Arc<Shared<Account>>, can_write: bool) {
    tokio::spawn(async move {
        while let Some(wish) = wishes.recv().await {
            match wish {
                Store::Read(answer) => {
                    let _ = answer.send(Some(kept.lock().unwrap().clone()));
                }
                Store::Write(account, done) => {
                    if can_write {
                        *kept.lock().unwrap() = account;
                    }
                    let _ = done.send(can_write);
                }
                Store::Changed => {}
            }
        }
    });
}

fn renewed(token: &str, refresh: &str) -> Value {
    json!({"access_token": token, "refresh_token": refresh, "expires_in": 3600})
}

/// The tokens that were given up for a new one.
fn spent(fake: &Fake) -> Vec<String> {
    let forms = fake.forms().into_iter().flat_map(|(_, form)| form);
    let refresh = forms.filter(|(name, _)| name == "refresh_token");
    refresh.map(|(_, value)| value).collect()
}

#[tokio::test]
async fn a_token_is_renewed_once_for_all_who_need_it() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let kept = Arc::new(Shared::new(account.clone()));
    let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone(), None, true);
    keeps(wishes, kept.clone(), true);
    fake.answers(200, renewed("eyJ-the-second-token", "rt-2"));
    let (one, two) = tokio::join!(plan.access(), plan.access());
    assert_eq!(one.unwrap().expose(), "eyJ-the-second-token");
    assert_eq!(two.unwrap().expose(), "eyJ-the-second-token");
    assert_eq!(spent(&fake), ["rt-1"]);
    assert_eq!(kept.lock().unwrap().refresh.as_deref(), Some("rt-2"));

    // Another Splitty has a newer one by now.
    plan.is_refused().await;
    kept.lock().unwrap().refresh = Some("rt-3".into());
    fake.answers(200, renewed("eyJ-the-fourth-token", "rt-4"));
    plan.access().await.unwrap();
    assert_eq!(spent(&fake), ["rt-3"]);

    // A fault on the way costs nobody their sign-in.
    for (status, answer) in [
        (503, json!({})),
        (403, json!("blocked")),
        (400, json!({"error": "invalid_request"})),
    ] {
        plan.is_refused().await;
        fake.answers(status, answer);
        assert_eq!(plan.access().await, Err(Failure::Unreachable));
        assert!(kept.lock().unwrap().is_signed_in());
    }

    // They have disconnected Splitty at OpenAI.
    fake.answers(400, json!({"error": "invalid_grant"}));
    assert_eq!(plan.access().await, Err(Failure::SignedOut));
    assert!(!kept.lock().unwrap().is_signed_in());
    Payer::Plan(plan.clone()).is_over().await;
    fake.forms();
    assert_eq!(plan.access().await, Err(Failure::SignedOut));
    assert!(fake.forms().is_empty(), "nothing is left to ask with");
}

/// The old token is spent once the request is out, so nobody may drop the
/// answer.
#[tokio::test]
async fn a_new_token_is_kept_when_nobody_waits_for_it_any_more() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    let kept = Arc::new(Shared::new(account.clone()));
    let (plan, wishes) = Plan::new(fake.provider.clone(), account, None, true);
    keeps(wishes, kept.clone(), true);
    fake.answers(200, renewed("eyJ-the-second-token", "rt-2"));
    // Asks and is gone. The answer comes on this thread, so not before that.
    tokio::select! { biased;
        _ = plan.access() => panic!("nobody has answered yet"),
        () = std::future::ready(()) => {}
    }
    let is_kept = async {
        while kept.lock().unwrap().refresh.as_deref() != Some("rt-2") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let in_time = tokio::time::timeout(Duration::from_secs(5), is_kept).await;
    in_time.expect("the new token is in the store");
}

#[tokio::test]
async fn two_splittys_never_use_the_same_token() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let directory = tempfile::tempdir().unwrap();
    let kept = Arc::new(Shared::new(account.clone()));
    let [one, two] = [(), ()].map(|()| {
        let lock = Some(directory.path().join("plan.lock"));
        let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone(), lock, true);
        keeps(wishes, kept.clone(), true);
        plan
    });
    fake.answers(200, renewed("eyJ-the-second-token", "rt-2"));
    fake.answers(200, renewed("eyJ-the-third-token", "rt-3"));
    let (first, second) = tokio::join!(one.access(), two.access());
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(spent(&fake), ["rt-1", "rt-2"]);
    assert_eq!(kept.lock().unwrap().refresh.as_deref(), Some("rt-3"));
}

/// The store has an old token that it does not let go.
#[tokio::test]
async fn a_store_that_is_behind_signs_nobody_out() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let kept = Arc::new(Shared::new(account.clone()));
    let (plan, wishes) = Plan::new(fake.provider.clone(), account, None, true);
    keeps(wishes, kept, false);
    for refresh in ["rt-2", "rt-3"] {
        fake.answers(200, renewed("eyJ-the-next-token", refresh));
        plan.access().await.unwrap();
        plan.is_refused().await;
    }
    assert_eq!(spent(&fake), ["rt-1", "rt-2"]);
    fake.answers(200, json!({}));
    let left = Left {
        here: true,
        there: false,
    };
    assert_eq!(plan.sign_out().await, left);
}

/// What the user has done in another Splitty holds here as well.
#[tokio::test]
async fn a_sign_out_in_another_splitty_is_not_undone() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let somebody = Account {
        client: "oaiapp_2".into(),
        ..account.clone()
    };
    for other in [account.signed_out(), somebody] {
        let kept = Arc::new(Shared::new(other.clone()));
        let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone(), None, true);
        keeps(wishes, kept.clone(), true);
        assert_eq!(plan.access().await, Err(Failure::SignedOut));
        Payer::Plan(plan.clone()).is_over().await;
        assert!(fake.forms().is_empty());
        assert!(*kept.lock().unwrap() == other, "the store stays as it is");
    }
}

#[tokio::test]
async fn a_sign_in_that_was_removed_from_the_store_has_ended() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let (plan, mut wishes) = Plan::new(fake.provider.clone(), account, None, true);
    let access = tokio::spawn(async move { plan.access().await });
    let Some(Store::Read(answer)) = wishes.recv().await else {
        panic!("it asks the store first");
    };
    answer.send(None).unwrap();
    assert_eq!(access.await.unwrap(), Err(Failure::SignedOut));
    assert!(matches!(wishes.recv().await, Some(Store::Changed)));
    assert!(fake.forms().is_empty());
}

#[tokio::test]
async fn signing_out_leaves_somebody_else_signed_in() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    let somebody = Account {
        client: "oaiapp_2".into(),
        ..account.clone()
    };
    for is_kept in [true, false] {
        fake.forms();
        let kept = Arc::new(Shared::new(somebody.clone()));
        let (plan, wishes) = Plan::new(fake.provider.clone(), account.clone(), None, is_kept);
        keeps(wishes, kept.clone(), true);
        fake.answers(200, json!({}));
        plan.sign_out().await;
        assert!(*kept.lock().unwrap() == somebody);
        let (path, form) = fake.forms().remove(0);
        assert_eq!(path, "/revoke");
        assert!(form.contains(&("client_id".into(), "oaiapp_1".into())));
    }
}

#[tokio::test]
async fn whoever_signs_out_is_signed_out_at_openai() {
    let fake = Fake::start().await;
    let account = signs_in(&fake).await;
    fake.forms();
    let kept = Arc::new(Shared::new(account.clone()));
    let (plan, wishes) = Plan::new(fake.provider.clone(), account, None, true);
    keeps(wishes, kept.clone(), true);
    fake.answers(200, json!({}));
    let left = Left {
        here: false,
        there: false,
    };
    assert_eq!(plan.sign_out().await, left);
    assert!(!kept.lock().unwrap().is_signed_in());
    let (path, form) = fake.forms().remove(0);
    assert_eq!(path, "/revoke");
    assert!(form.contains(&("token".into(), "rt-1".into())));
    assert_eq!(plan.access().await, Err(Failure::SignedOut));
}
