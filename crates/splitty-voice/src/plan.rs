//! The ChatGPT plan of the user, as another way to pay for the model of the
//! assistant. They sign in on the pages of OpenAI in their browser, which hands
//! a code to this computer. What lasts of that is one token that gets new ones,
//! each for an hour. It is as good as a key: it is kept where the key is, and
//! nobody reads it in a log.
use crate::service::{Connection, Failure, Key, Service};
use crate::{web, worker};
use base64::prelude::{Engine as _, BASE64_URL_SAFE_NO_PAD};
use ring::digest;
use ring::rand::{SecureRandom as _, SystemRandom};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::fs::{File, TryLockError};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch, Mutex};
use tokio::task::JoinSet;
use tokio::time::Instant;

const NAME: &str = "Splitty";
const MODEL_PLACE: &str = "responses";
/// Whoever signs in for the first time has no number of their own yet.
const NEW: &str = "dynamic_agent_client";
/// The right to use the plan, which the user can leave out.
const PLAN: &str = "chatgpt.tokens.use.direct";
const RIGHTS: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const CALLBACK: &str = "/auth/callback";
/// So long the user may take in their browser.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// A token is renewed so long before its end.
const EARLY: Duration = Duration::from_secs(5 * 60);
/// So long it waits for another Splitty that renews.
const LOCKED: Duration = Duration::from_secs(30);
const MAX_REQUEST: usize = 16 * 1024;
const MOST_VISITS: usize = 64;
const COOKIE: &str = "splitty-sign-in";

/// Where the user signs in, and what for.
#[derive(Clone, Debug)]
pub struct Provider {
    issuer: String,
    authorize: String,
    token: String,
    revoke: String,
    keys: String,
    resource: String,
}

impl Provider {
    pub fn openai() -> Self {
        let issuer = "https://auth.openai.com";
        Self {
            issuer: issuer.into(),
            authorize: format!("{issuer}/api/accounts/authorize"),
            token: format!("{issuer}/api/accounts/oauth/token"),
            revoke: format!("{issuer}/api/accounts/oauth/revoke"),
            keys: format!("{issuer}/.well-known/jwks.json"),
            resource: "https://api.openai.com/v1".into(),
        }
    }

    /// One of a test on this computer.
    #[doc(hidden)]
    pub fn local(port: u16) -> Self {
        let issuer = format!("http://127.0.0.1:{port}");
        Self {
            authorize: format!("{issuer}/authorize"),
            token: format!("{issuer}/token"),
            revoke: format!("{issuer}/revoke"),
            keys: format!("{issuer}/keys"),
            resource: "https://api.openai.com/v1".into(),
            issuer,
        }
    }
}

/// Why nobody is signed in.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("You have not allowed Splitty to use your ChatGPT plan.")]
    Declined,
    #[error("Nobody has signed in.")]
    TookTooLong,
    #[error(
        "This is another ChatGPT account than before. To change it, choose “Use another account”."
    )]
    Another,
    #[error("The answer of the sign-in could not be verified.")]
    Unverified,
    #[error("This computer did not let Splitty wait for the browser: {0}")]
    NoListener(String),
    #[error(transparent)]
    Service(#[from] Failure),
}

/// What is kept of an account, in the credential store.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// The number of Splitty for this account on this computer.
    client: String,
    host: String,
    subject: String,
    pub email: String,
    /// None once they have signed out. They are known the next time.
    refresh: Option<String>,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Account(…)")
    }
}

impl Account {
    pub fn from_secret(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// For the credential store.
    pub fn expose(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn is_signed_in(&self) -> bool {
        self.refresh.is_some()
    }

    /// This computer without anybody, for somebody else to sign in.
    #[must_use]
    pub fn of_nobody(&self) -> Self {
        Self {
            client: String::new(),
            host: self.host.clone(),
            subject: String::new(),
            email: String::new(),
            refresh: None,
        }
    }

    /// Whether it says who signs in the next time.
    pub fn is_known(&self) -> bool {
        !self.client.is_empty()
    }

    /// The same one, without anything that is good for a request.
    #[must_use]
    pub fn signed_out(&self) -> Self {
        Self {
            refresh: None,
            ..self.clone()
        }
    }
}

/// What the plan wants of the credential store, which only the application
/// reaches. Another Splitty on this computer uses the same.
pub enum Store {
    /// No answer means that the store cannot be read.
    Read(oneshot::Sender<Option<Account>>),
    /// The answer is whether the store is like that from now on.
    Write(Account, oneshot::Sender<bool>),
    /// Another Splitty has signed out there, or signed somebody else in. This
    /// plan is over.
    Changed,
}

/// What the store has beside what is known here.
#[derive(Debug, PartialEq, Eq)]
enum Kept {
    Same,
    /// Another Splitty has renewed it.
    Newer,
    Gone,
}

/// What of a sign-in may still be good after signing out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Left {
    /// The credential store of this computer still has it.
    pub here: bool,
    /// OpenAI may not know that it has ended.
    pub there: bool,
}

struct Access {
    token: Key,
    until: Instant,
}

struct Session {
    account: Account,
    access: Option<Access>,
    /// The store has had this account as it is here. Otherwise it is behind,
    /// and says nothing.
    is_kept: bool,
}

impl Session {
    /// What another Splitty has put into the store.
    fn takes_over(&mut self, stored: Option<Option<Account>>) -> Kept {
        let Some(stored) = stored.filter(|_| self.is_kept) else {
            return Kept::Same;
        };
        let is_ours = |it: &Account| it.client == self.account.client && it.is_signed_in();
        let Some(stored) = stored.filter(is_ours) else {
            return Kept::Gone;
        };
        if stored.refresh == self.account.refresh {
            return Kept::Same;
        }
        self.account = stored;
        Kept::Newer
    }

    fn token(&self) -> Option<Key> {
        let access = self.access.as_ref()?;
        (access.until > Instant::now() + EARLY).then(|| access.token.clone())
    }
}

struct Inner {
    id: u64,
    provider: Provider,
    /// A file that whoever renews holds, so that only one does.
    lock: Option<PathBuf>,
    store: UnboundedSender<Store>,
    session: Mutex<Session>,
    /// They have signed out.
    is_over: watch::Sender<bool>,
}

/// The plan of an account that is signed in.
#[derive(Clone)]
pub struct Plan(Arc<Inner>);

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Plan(…)")
    }
}

impl Plan {
    /// The application carries out what comes from the second part. Every
    /// Splitty that uses the same store names the same `lock`. `is_kept` says
    /// that the account is from there.
    pub fn new(
        provider: Provider,
        account: Account,
        lock: Option<PathBuf>,
        is_kept: bool,
    ) -> (Self, UnboundedReceiver<Store>) {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let (store, wishes) = unbounded_channel();
        let session = Session {
            account,
            access: None,
            is_kept,
        };
        let inner = Inner {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            provider,
            lock,
            store,
            session: Mutex::new(session),
            is_over: watch::Sender::new(false),
        };
        (Self(Arc::new(inner)), wishes)
    }

    /// One with a token that is good for a while, and no store.
    #[cfg(any(test, feature = "test-util"))]
    pub fn ready(token: &str) -> Self {
        let account = Account {
            client: "oaiapp_test".into(),
            host: host_id(),
            subject: "user-test".into(),
            email: "user@example.com".into(),
            refresh: None,
        };
        let (plan, _) = Self::new(Provider::local(9), account, None, false);
        let access = Access {
            token: Key::token(token).expect("a token"),
            until: Instant::now() + Duration::from_secs(3600),
        };
        if let Ok(mut session) = plan.0.session.try_lock() {
            session.access = Some(access);
        }
        plan
    }

    /// What a request needs. It is the same for an hour, and then a new one.
    pub(crate) async fn access(&self) -> Result<Key, Failure> {
        if let Some(token) = self.0.session.lock().await.token() {
            return Ok(token);
        }
        // Whoever asks can go before the answer is there. The old token is
        // spent by then, so the new one has to be kept all the same.
        let (done, result) = oneshot::channel();
        let plan = self.clone();
        worker::spawn(async move {
            let _ = done.send(plan.renewed().await);
        });
        result.await.unwrap_or(Err(Failure::Unreachable))
    }

    async fn renewed(&self) -> Result<Key, Failure> {
        let mut session = self.0.session.lock().await;
        // Another request has waited for the same.
        if let Some(token) = session.token() {
            return Ok(token);
        }
        if self.has_ended() {
            return Err(Failure::SignedOut);
        }
        session.access = None;
        let _alone = self.alone().await?;
        let mut kept = session.takes_over(self.stored().await);
        loop {
            if kept == Kept::Gone {
                session.account.refresh = None;
                self.0.is_over.send_replace(true);
                let _ = self.0.store.send(Store::Changed);
                return Err(Failure::SignedOut);
            }
            let refresh = session.account.refresh.clone().ok_or(Failure::SignedOut)?;
            match self.renew(&session.account, &refresh).await {
                Ok((account, access)) => {
                    session.account = account.clone();
                    session.is_kept = self.writes(account).await;
                    let token = access.token.clone();
                    session.access = Some(access);
                    return Ok(token);
                }
                Err(Failure::SignedOut) => {
                    // Where nothing can be locked another one may be sooner.
                    kept = session.takes_over(self.stored().await);
                    if kept != Kept::Same {
                        continue;
                    }
                    session.account.refresh = None;
                    self.0.is_over.send_replace(true);
                    self.writes(session.account.clone()).await;
                    return Err(Failure::SignedOut);
                }
                Err(failure) => return Err(failure),
            }
        }
    }

    /// Wait until no other Splitty renews. OpenAI takes a token only once.
    async fn alone(&self) -> Result<Option<File>, Failure> {
        let Some(path) = &self.0.lock else {
            return Ok(None);
        };
        let open = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path);
        let Ok(file) = open else { return Ok(None) };
        let until = Instant::now() + LOCKED;
        while Instant::now() < until {
            match file.try_lock() {
                Ok(()) => return Ok(Some(file)),
                Err(TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(TryLockError::Error(_)) => return Ok(None),
            }
        }
        Err(Failure::Unreachable)
    }

    /// Whether nobody pays with it any more.
    pub fn has_ended(&self) -> bool {
        *self.0.is_over.borrow()
    }

    pub fn is(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }

    /// The service does not take what `access` has given. The next one is new.
    async fn is_refused(&self) {
        self.0.session.lock().await.access = None;
    }

    /// What is in the store, where it can be read.
    async fn stored(&self) -> Option<Option<Account>> {
        let (answer, stored) = oneshot::channel();
        let _ = self.0.store.send(Store::Read(answer));
        stored.await.ok()
    }

    async fn writes(&self, account: Account) -> bool {
        let (done, written) = oneshot::channel();
        let _ = self.0.store.send(Store::Write(account, done));
        written.await.unwrap_or(false)
    }

    /// Put who has just signed in into the store.
    pub fn keep(&self) -> impl Future<Output = ()> {
        let plan = self.clone();
        let (done, result) = oneshot::channel();
        worker::spawn(async move {
            let mut session = plan.0.session.lock().await;
            let _alone = plan.alone().await;
            session.is_kept = plan.writes(session.account.clone()).await;
            let _ = done.send(());
        });
        async move {
            let _ = result.await;
        }
    }

    async fn renew(&self, account: &Account, refresh: &str) -> Result<(Account, Access), Failure> {
        let form = web::form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &account.client),
            ("refresh_token", refresh),
            ("resource", &self.0.provider.resource),
        ]);
        let (status, body) = web::request(&self.0.provider.token, Some(form)).await?;
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        match status {
            200 => {
                let access = access_of(&body).ok_or(Failure::Unreachable)?;
                let refresh = body["refresh_token"].as_str().unwrap_or(refresh).to_owned();
                let refresh = Some(refresh);
                let account = account.clone();
                Ok((Account { refresh, ..account }, access))
            }
            429 => Err(Failure::Limit),
            // Anything else can be a fault on the way, which ends nothing.
            _ if has_ended(&body) => Err(Failure::SignedOut),
            _ => Err(Failure::Unreachable),
        }
    }

    /// Ends it here, and then at OpenAI.
    pub fn sign_out(&self) -> impl Future<Output = Left> {
        let plan = self.clone();
        let (done, result) = oneshot::channel();
        worker::spawn(async move {
            plan.0.is_over.send_replace(true);
            let mut session = plan.0.session.lock().await;
            let alone = plan.alone().await;
            session.access = None;
            let client = session.account.client.clone();
            let stored = plan.stored().await;
            let is_anothers = matches!(&stored, Some(Some(account)) if account.client != client);
            let _ = session.takes_over(stored);
            let refresh = session.account.refresh.take();
            let here = match is_anothers {
                true => plan.0.store.send(Store::Changed).is_err(),
                false => !plan.writes(session.account.clone()).await,
            };
            drop(alone);
            let there = match refresh {
                Some(refresh) => plan
                    .revoke(&session.account.client, &refresh)
                    .await
                    .is_err(),
                None => false,
            };
            let _ = done.send(Left { here, there });
        });
        let unknown = Left {
            here: true,
            there: true,
        };
        async move { result.await.unwrap_or(unknown) }
    }

    async fn revoke(&self, client: &str, refresh: &str) -> Result<(), Failure> {
        let fields = [
            ("token", refresh),
            ("token_type_hint", "refresh_token"),
            ("client_id", client),
        ];
        let address = &self.0.provider.revoke;
        for wait in [1, 3] {
            if let Ok((200, _)) = web::request(address, Some(web::form(&fields))).await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        match web::request(address, Some(web::form(&fields))).await? {
            (200, _) => Ok(()),
            _ => Err(Failure::Unreachable),
        }
    }
}

/// Who pays for the model.
#[derive(Clone, Debug)]
pub enum Payer {
    Key(Key),
    Plan(Plan),
}

impl From<Key> for Payer {
    fn from(key: Key) -> Self {
        Self::Key(key)
    }
}

impl Payer {
    /// Another number is another plan. All keys have the same.
    pub fn id(&self) -> u64 {
        match self {
            Self::Key(_) => 0,
            Self::Plan(Plan(plan)) => plan.id,
        }
    }

    pub(crate) fn is_plan(&self) -> bool {
        matches!(self, Self::Plan(_))
    }

    /// Waits until nobody pays any more.
    pub(crate) async fn is_over(&self) {
        if let Self::Plan(plan) = self {
            let mut is_over = plan.0.is_over.subscribe();
            if is_over.wait_for(|is_over| *is_over).await.is_ok() {
                return;
            }
        }
        std::future::pending().await
    }

    /// A connection to the model.
    pub(crate) async fn connect(&self, service: &Service) -> Result<Connection, Failure> {
        let plan = match self {
            Self::Key(key) => return Connection::open(service, MODEL_PLACE, key).await,
            Self::Plan(plan) => plan,
        };
        if plan.has_ended() {
            return Err(Failure::SignedOut);
        }
        let service = service.clone().on_a_plan();
        // What was good for an hour can end before that.
        for _ in 0..2 {
            let token = plan.access().await?;
            match Connection::open(&service, MODEL_PLACE, &token).await {
                Err(Failure::Key) => plan.is_refused().await,
                opened => return opened,
            }
        }
        Err(Failure::SignedOut)
    }
}

/// Whether OpenAI says that nobody gets anything for this token any more.
fn has_ended(body: &Value) -> bool {
    let error = &body["error"];
    let code = error.as_str().or_else(|| error["code"].as_str());
    matches!(
        code,
        Some(
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        )
    )
}

fn access_of(body: &Value) -> Option<Access> {
    let token = Key::token(body["access_token"].as_str()?)?;
    let lasts = Duration::from_secs(body["expires_in"].as_u64().unwrap_or(3600));
    let until = Instant::now() + lasts;
    Some(Access { token, until })
}

fn random<const N: usize>() -> String {
    let mut bytes = [0; N];
    // Without chance there is no secret, and nothing to go on with.
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system has random numbers");
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

fn host_id() -> String {
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system has random numbers");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts = [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ];
    format!("urn:uuid:{}", parts.join("-"))
}

/// Somebody is signing in. Dropping it ends that.
struct Attempt {
    provider: Provider,
    client: Option<String>,
    subject: Option<String>,
    host: String,
    state: String,
    nonce: String,
    verifier: String,
    /// The browser opens this, and gets the address at OpenAI there. Other
    /// programs see what a browser is started with.
    start: String,
    /// Only the browser that was there first has this.
    browser: String,
    place: String,
    back: String,
}

/// What a browser asks for, and what it got from here before.
struct Visit {
    stream: TcpStream,
    target: String,
    browser: Option<String>,
}

/// Waits for the user in their browser. The first part of the answer is the
/// address to open there. `known` has signed in here before.
pub async fn sign_in(
    provider: Provider,
    known: Option<Account>,
) -> Result<(String, impl Future<Output = Result<Account, Problem>>), Problem> {
    let (ready, started) = oneshot::channel();
    let (done, result) = oneshot::channel();
    worker::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(listener) => listener,
            Err(error) => {
                let _ = ready.send(Err(Problem::NoListener(error.to_string())));
                return;
            }
        };
        let port = listener.local_addr().map_or(0, |address| address.port());
        let attempt = Attempt::new(provider, known.as_ref(), port);
        let opens = format!("{}{}", attempt.place, attempt.start);
        if ready.send(Ok(opens)).is_err() {
            return;
        }
        let address = attempt.address(known.as_ref());
        let mut done = done;
        tokio::select! {
            result = tokio::time::timeout(PATIENCE, attempt.waits(listener, &address)) => {
                let _ = done.send(result.unwrap_or(Err(Problem::TookTooLong)));
            }
            () = done.closed() => {}
        }
    });
    let gone = Problem::Service(Failure::Unreachable);
    let address = started.await.unwrap_or(Err(gone.clone()))?;
    Ok((address, async move { result.await.unwrap_or(Err(gone)) }))
}

impl Attempt {
    fn new(provider: Provider, known: Option<&Account>, port: u16) -> Self {
        let user = known.filter(|known| known.is_known());
        Self {
            provider,
            client: user.map(|known| known.client.clone()),
            subject: user.map(|known| known.subject.clone()),
            host: known.map_or_else(host_id, |known| known.host.clone()),
            state: random::<24>(),
            nonce: random::<24>(),
            verifier: random::<48>(),
            start: format!("/start/{}", random::<24>()),
            browser: random::<24>(),
            place: format!("http://127.0.0.1:{port}"),
            back: format!("http://127.0.0.1:{port}{CALLBACK}"),
        }
    }

    fn address(&self, known: Option<&Account>) -> String {
        let proof = digest::digest(&digest::SHA256, self.verifier.as_bytes());
        let proof = BASE64_URL_SAFE_NO_PAD.encode(proof);
        let mut fields = vec![
            ("client_id", self.client.as_deref().unwrap_or(NEW)),
            ("ext_agent_host_id", &self.host),
            ("response_type", "code"),
            ("redirect_uri", &self.back),
            ("scope", RIGHTS),
            ("resource", &self.provider.resource),
            ("state", &self.state),
            ("nonce", &self.nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &proof),
        ];
        match known.filter(|known| known.is_known()) {
            Some(known) => fields.push(("login_hint", &known.email)),
            None => fields.push(("agent_name_hint", NAME)),
        }
        format!("{}?{}", self.provider.authorize, web::form(&fields))
    }

    /// Only the browser that began here can go on. Anybody else on this
    /// computer who finds the port is sent away, and holds nobody up.
    async fn waits(&self, listener: TcpListener, address: &str) -> Result<Account, Problem> {
        let mut visits = JoinSet::new();
        let mut has_begun = false;
        loop {
            let visit = tokio::select! {
                visitor = listener.accept() => {
                    let Ok((stream, _)) = visitor else {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    // No browser comes with so many that say nothing.
                    if visits.len() >= MOST_VISITS {
                        visits.abort_all();
                    }
                    visits.spawn(tokio::time::timeout(Duration::from_secs(5), asks(stream)));
                    continue;
                }
                Some(visit) = visits.join_next() => visit,
            };
            let Ok(Ok(Some(mut visit))) = visit else {
                continue;
            };
            if visit.target == self.start && !std::mem::replace(&mut has_begun, true) {
                self.leads_on(&mut visit.stream, address).await;
                continue;
            }
            let mut stream = visit.stream;
            let Some(fields) = self.fields(&visit.target) else {
                answers(&mut stream, 404, "There is nothing here.").await;
                continue;
            };
            if visit.browser.as_ref() != Some(&self.browser) {
                let says = "Please go on in the browser that Splitty has opened.";
                answers(&mut stream, 403, says).await;
                continue;
            }
            let field = |name: &str| {
                let mut fields = fields.iter();
                fields.find_map(|(its, value)| (its == name).then_some(value.as_str()))
            };
            let result = match (field("error"), field("code")) {
                (Some("access_denied"), _) => Err(Problem::Declined),
                (None, Some(code)) => self.goes_on(code, field("client_id")).await,
                _ => Err(Problem::Unverified),
            };
            let (status, says) = match &result {
                Ok(_) => (
                    200,
                    "You are signed in. Splitty goes on, and you can close this page.",
                ),
                Err(Problem::Declined) => (
                    200,
                    "Splitty does not use your plan. You can close this page.",
                ),
                Err(_) => (400, "This did not work. Splitty says more about it."),
            };
            answers(&mut stream, status, says).await;
            return result;
        }
    }

    /// To OpenAI, with something to know this browser by when it is back.
    async fn leads_on(&self, stream: &mut TcpStream, address: &str) {
        let head = format!(
            "HTTP/1.1 302 {NAME}\r\nLocation: {address}\r\nContent-Length: 0\r\n\
             Set-Cookie: {COOKIE}={}; Path={CALLBACK}; HttpOnly; SameSite=Lax; Max-Age={}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Connection: close\r\n\r\n",
            self.browser,
            PATIENCE.as_secs()
        );
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.shutdown().await;
    }

    /// What the browser brings along, where it is from this attempt.
    fn fields(&self, target: &str) -> Option<Vec<(String, String)>> {
        let query = target.strip_prefix(CALLBACK)?.strip_prefix('?')?;
        let fields: Vec<_> = query.split('&').filter_map(field).collect();
        let is_ours = |(name, value): &(String, String)| name == "state" && *value == self.state;
        fields.iter().any(is_ours).then_some(fields)
    }

    async fn goes_on(&self, code: &str, issued: Option<&str>) -> Result<Account, Problem> {
        let client = match (&self.client, issued) {
            (Some(known), Some(issued)) if known != issued => return Err(Problem::Another),
            (Some(known), _) => known.clone(),
            (None, Some(issued)) if issued != NEW => issued.to_owned(),
            (None, _) => return Err(Problem::Unverified),
        };
        let form = web::form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("code", code),
            ("code_verifier", &self.verifier),
            ("redirect_uri", &self.back),
            ("resource", &self.provider.resource),
        ]);
        let (status, body) = web::request(&self.provider.token, Some(form)).await?;
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        if status != 200 {
            return Err(Problem::Unverified);
        }
        let identity = body["id_token"].as_str().ok_or(Problem::Unverified)?;
        let (_, keys) = web::request(&self.provider.keys, None).await?;
        let keys: Value = serde_json::from_slice(&keys).unwrap_or_default();
        let claims = self
            .claims(identity, &keys, &client)
            .ok_or(Problem::Unverified)?;
        let subject = claims["sub"].as_str().ok_or(Problem::Unverified)?;
        if self.subject.as_ref().is_some_and(|known| known != subject) {
            return Err(Problem::Another);
        }
        let rights = body["scope"].as_str().unwrap_or_default();
        if !rights.split(' ').any(|right| right == PLAN) {
            return Err(Problem::Declined);
        }
        let refresh = body["refresh_token"].as_str().ok_or(Problem::Unverified)?;
        Ok(Account {
            client,
            host: self.host.clone(),
            subject: subject.into(),
            email: claims["email"].as_str().unwrap_or_default().into(),
            refresh: Some(refresh.into()),
        })
    }

    /// What the token says of the user, where OpenAI has signed it for this
    /// attempt.
    fn claims(&self, token: &str, keys: &Value, client: &str) -> Option<Value> {
        let (signed, signature) = token.rsplit_once('.')?;
        let (header, claims) = signed.split_once('.')?;
        let header = decoded(header)?;
        if header["alg"] != "RS256" {
            return None;
        }
        let mut keys = keys["keys"].as_array()?.iter();
        let key = keys.find(|key| key["kid"] == header["kid"] && key["kty"] == "RSA")?;
        let number = |name: &str| BASE64_URL_SAFE_NO_PAD.decode(key[name].as_str()?).ok();
        let key = RsaPublicKeyComponents {
            n: number("n")?,
            e: number("e")?,
        };
        let signature = BASE64_URL_SAFE_NO_PAD.decode(signature).ok()?;
        key.verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
            .ok()?;
        let claims = decoded(claims)?;
        let is_for_us = match &claims["aud"] {
            Value::Array(all) => all.iter().any(|one| one == client),
            one => one == client,
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let is_valid = claims["iss"] == self.provider.issuer.as_str()
            && claims["nonce"] == self.nonce.as_str()
            && claims["exp"].as_u64()? > now;
        (is_for_us && is_valid).then_some(claims)
    }
}

fn decoded(part: &str) -> Option<Value> {
    serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

/// One field of an address.
fn field(text: &str) -> Option<(String, String)> {
    let (name, value) = text.split_once('=')?;
    let plain = |text: &str| {
        let (mut bytes, mut rest) = (Vec::new(), text.bytes());
        while let Some(byte) = rest.next() {
            bytes.push(match byte {
                b'+' => b' ',
                b'%' => {
                    let digits = [rest.next()?, rest.next()?];
                    u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
                }
                _ => byte,
            });
        }
        String::from_utf8(bytes).ok()
    };
    Some((plain(name)?, plain(value)?))
}

async fn asks(mut stream: TcpStream) -> Option<Visit> {
    let mut read = Vec::new();
    let mut piece = [0; 2048];
    while !read.windows(4).any(|end| end == b"\r\n\r\n") {
        let count = stream
            .read(&mut piece)
            .await
            .ok()
            .filter(|count| *count > 0)?;
        read.extend_from_slice(&piece[..count]);
        if read.len() > MAX_REQUEST {
            return None;
        }
    }
    let read = String::from_utf8(read).ok()?;
    let mut lines = read.lines();
    let mut first = lines.next()?.split(' ');
    let is_get = first.next()? == "GET";
    let target = first.next().filter(|_| is_get)?.to_owned();
    let browser = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
        .flat_map(|(_, cookies)| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE).then(|| value.to_owned()));
    Some(Visit {
        stream,
        target,
        browser,
    })
}

async fn answers(stream: &mut TcpStream, status: u16, says: &str) {
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{NAME}</title>\
         <body style=\"font:16px system-ui;margin:4em\">{says}</body>"
    );
    // The address has a code in it, which nobody else shall get to see.
    let head = format!(
        "HTTP/1.1 {status} {NAME}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Connection: close\r\n\r\n",
        page.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(page.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests;
