//! The ChatGPT plan of the user, as all windows share it: who is signed in,
//! and what of that the credential store of the system keeps.
use super::Voice;
use gpui_kit::{App, AsyncApp};
#[cfg(all(test, feature = "ui-test-support"))]
use splitty_voice::plan::Provider;
use splitty_voice::plan::{self, Account, Payer, Plan, Problem, Store};

const ADDRESS: &str = "splitty://auth.openai.com";
const USER: &str = "Splitty";

#[derive(Clone, Default)]
pub(crate) enum Membership {
    /// Nobody has looked yet, for the same reason as with the key.
    #[default]
    Unknown,
    /// Whoever was signed in before is known.
    Out(Option<Account>),
    In {
        plan: Plan,
        email: String,
        /// The system keeps it. Otherwise it lasts until the app ends.
        is_kept: bool,
    },
}

/// The first is none where the system does not answer.
async fn read(cx: &mut AsyncApp) -> Option<Option<Account>> {
    let reading = cx.update(|cx| cx.read_credentials(ADDRESS));
    let found = reading.await.ok()?;
    let secret =
        found.and_then(|(user, secret)| String::from_utf8(secret).ok().filter(|_| user == USER));
    Some(secret.and_then(|secret| Account::from_secret(&secret)))
}

/// Whether the system keeps it from now on.
async fn write(account: &Account, cx: &mut AsyncApp) -> bool {
    let secret = account.expose();
    let writing = cx.update(|cx| cx.write_credentials(ADDRESS, USER, secret.as_bytes()));
    writing.await.is_ok()
}

async fn remove(cx: &mut AsyncApp) -> bool {
    let removing = cx.update(|cx| cx.delete_credentials(ADDRESS));
    removing.await.is_ok()
}

impl Voice {
    pub(crate) fn membership(cx: &mut App) -> Membership {
        Self::get(cx).membership.clone()
    }

    /// Ask the system who is signed in, once.
    pub(crate) async fn find_membership(cx: &mut AsyncApp) {
        let is_unknown = |cx: &mut App| matches!(Self::get(cx).membership, Membership::Unknown);
        if !cx.update(is_unknown) {
            return;
        }
        let found = read(cx).await.flatten();
        cx.update(|cx| {
            if !is_unknown(cx) {
                return;
            }
            match found {
                Some(account) if account.is_signed_in() => {
                    Self::joins(account, true, cx);
                }
                known => Self::get(cx).membership = Membership::Out(known),
            }
            cx.refresh_windows();
        });
    }

    fn joins(account: Account, is_kept: bool, cx: &mut App) -> Plan {
        let email = account.email.clone();
        let voice = Self::get(cx);
        // One with settings of its own does not see it. The store tells both
        // what the other one has done.
        let lock = voice.file.path().with_file_name("plan.lock");
        let (plan, mut wishes) = Plan::new(voice.provider.clone(), account, Some(lock), is_kept);
        // It ends with the plan.
        cx.spawn(async move |cx| {
            let mut was_kept = is_kept;
            while let Some(wish) = wishes.recv().await {
                match wish {
                    Store::Read(answer) => {
                        if let Some(stored) = read(cx).await {
                            let _ = answer.send(stored);
                        }
                    }
                    Store::Write(account, done) => {
                        let is_in = account.is_signed_in();
                        let mut is_done = write(&account, cx).await;
                        if !is_in && !is_done {
                            is_done = !was_kept || remove(cx).await;
                        }
                        was_kept |= is_in && is_done;
                        cx.update(|cx| {
                            let membership = &mut Self::get(cx).membership;
                            match membership {
                                _ if !is_in => *membership = Membership::Out(Some(account)),
                                Membership::In { is_kept, .. } => *is_kept = is_done,
                                _ => {}
                            }
                            cx.refresh_windows();
                        });
                        let _ = done.send(is_done);
                    }
                    Store::Changed => {
                        cx.update(|cx| Self::get(cx).membership = Membership::Unknown);
                        Self::find_membership(cx).await;
                    }
                }
            }
        })
        .detach();
        Self::get(cx).membership = Membership::In {
            plan: plan.clone(),
            email,
            is_kept,
        };
        plan
    }

    /// The user signs in on the pages of OpenAI, in their browser, and their
    /// plan pays from then on. Dropping this ends the wait for them.
    pub(crate) async fn sign_in(is_another: bool, cx: &mut AsyncApp) -> Result<(), String> {
        Self::find_membership(cx).await;
        let (provider, known) = cx.update(|cx| {
            let voice = Self::get(cx);
            let known = match &voice.membership {
                Membership::Out(known) => known.clone(),
                _ => None,
            };
            (voice.provider.clone(), known)
        });
        let known = known.map(|known| match is_another {
            true => known.of_nobody(),
            false => known,
        });
        let told = |problem: Problem| problem.to_string();
        let (address, result) = plan::sign_in(provider, known).await.map_err(told)?;
        cx.update(|cx| cx.open_url(&address));
        let account = result.await.map_err(told)?;
        let plan = cx.update(|cx| Self::joins(account, false, cx));
        plan.keep().await;
        cx.update(|cx| {
            cx.refresh_windows();
            Self::change(|settings| settings.plan = true, cx)
                .map_err(|error| format!("That your plan pays was not saved: {error}"))
        })
    }

    /// Nobody is signed in on this computer after this, and the plan pays no
    /// more.
    pub(crate) async fn sign_out(cx: &mut AsyncApp) -> Result<(), &'static str> {
        let Membership::In { plan, .. } = cx.update(Self::membership) else {
            return Ok(());
        };
        let is_saved = cx.update(|cx| Self::change(|settings| settings.plan = false, cx));
        let left = plan.sign_out().await;
        cx.update(|cx| {
            // Also where nobody has carried out what the plan wants.
            let membership = &mut Self::get(cx).membership;
            if matches!(membership, Membership::In { plan: now, .. } if now.is(&plan)) {
                *membership = Membership::Out(None);
            }
            cx.refresh_windows();
        });
        match (left.there, left.here) {
            (true, true) => Err(
                "OpenAI could not be told, and the keyring of this system still has your sign-in. \
                 Disconnect Splitty in the settings of ChatGPT.",
            ),
            (true, false) => Err(
                "You are signed out here, but OpenAI could not be told. Disconnect Splitty in the \
                 settings of ChatGPT.",
            ),
            // It is good for nothing any more.
            (false, true) => Err(
                "You are signed out, but the keyring of this system did not let the entry \
                 “splitty://auth.openai.com” go. You can remove it there.",
            ),
            _ if is_saved.is_err() => {
                Err("You are signed out. Who pays instead was not saved, so choose that here.")
            }
            _ => Ok(()),
        }
    }

    /// Who pays for the model, as far as that is known without asking the
    /// system. Where the user has chosen their plan, their key does not step
    /// in: that is a bill which they do not expect.
    pub(crate) fn payer(cx: &mut App) -> Option<Payer> {
        let voice = Self::get(cx);
        if !voice.file.settings().plan {
            return Self::key(cx).map(Payer::Key);
        }
        match &voice.membership {
            Membership::In { plan, .. } if !plan.has_ended() => Some(Payer::Plan(plan.clone())),
            _ => None,
        }
    }

    /// The same, and the system is asked where that is needed.
    pub(crate) async fn find_payer(cx: &mut AsyncApp) -> Option<Payer> {
        match cx.update(|cx| Self::get(cx).file.settings().plan) {
            true => Self::find_membership(cx).await,
            false => drop(Self::find_key(cx).await),
        }
        cx.update(Self::payer)
    }
}

impl Voice {
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn membership_fixture(provider: Provider, membership: Membership, cx: &mut App) {
        let voice = Self::get(cx);
        (voice.provider, voice.membership) = (provider, membership);
    }
}
