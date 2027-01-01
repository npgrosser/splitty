//! The ChatGPT plan of the user, as all windows share it: who is signed in,
//! and what of that the credential store of the system keeps.
use super::Voice;
use gpui_kit::{App, AsyncApp};
#[cfg(all(test, feature = "ui-test-support"))]
use splitty_voice::plan::Provider;
use splitty_voice::plan::{self, Account, Payer, Plan, Problem, Store};
use splitty_voice::service::Failure;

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

async fn read(cx: &mut AsyncApp) -> Option<Account> {
    let reading = cx.update(|cx| cx.read_credentials(ADDRESS));
    let (user, secret) = reading.await.ok().flatten()?;
    let secret = String::from_utf8(secret).ok().filter(|_| user == USER)?;
    Account::from_secret(&secret)
}

/// Whether the system keeps it from now on.
async fn write(account: &Account, cx: &mut AsyncApp) -> bool {
    let secret = account.expose();
    let writing = cx.update(|cx| cx.write_credentials(ADDRESS, USER, secret.as_bytes()));
    writing.await.is_ok()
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
        let found = read(cx).await;
        cx.update(|cx| {
            if !is_unknown(cx) {
                return;
            }
            match found {
                Some(account) if account.is_signed_in() => Self::joins(account, true, cx),
                known => Self::get(cx).membership = Membership::Out(known),
            }
            cx.refresh_windows();
        });
    }

    fn joins(account: Account, is_kept: bool, cx: &mut App) {
        let email = account.email.clone();
        let (plan, mut wishes) = Plan::new(Self::get(cx).provider.clone(), account);
        // It ends with the plan.
        cx.spawn(async move |cx| {
            while let Some(wish) = wishes.recv().await {
                match wish {
                    Store::Read(answer) => {
                        let _ = answer.send(read(cx).await);
                    }
                    Store::Write(account, done) => {
                        let has_kept = write(&account, cx).await;
                        cx.update(|cx| {
                            let membership = &mut Self::get(cx).membership;
                            match membership {
                                _ if !account.is_signed_in() => {
                                    *membership = Membership::Out(Some(account));
                                }
                                Membership::In { is_kept, .. } => *is_kept = has_kept,
                                _ => {}
                            }
                            cx.refresh_windows();
                        });
                        let _ = done.send(());
                    }
                }
            }
        })
        .detach();
        Self::get(cx).membership = Membership::In {
            plan,
            email,
            is_kept,
        };
    }

    /// The user signs in on the pages of OpenAI, in their browser. Dropping
    /// this ends the wait for them.
    pub(crate) async fn sign_in(cx: &mut AsyncApp) -> Result<(), Problem> {
        Self::find_membership(cx).await;
        let (provider, known) = cx.update(|cx| {
            let voice = Self::get(cx);
            let known = match &voice.membership {
                Membership::Out(known) => known.clone(),
                _ => None,
            };
            (voice.provider.clone(), known)
        });
        let (address, result) = plan::sign_in(provider, known).await?;
        cx.update(|cx| cx.open_url(&address));
        let account = result.await?;
        let is_kept = write(&account, cx).await;
        cx.update(|cx| {
            Self::joins(account, is_kept, cx);
            cx.refresh_windows();
        });
        Ok(())
    }

    /// Nobody is signed in on this computer after this. The error says that
    /// OpenAI may not know of that.
    pub(crate) async fn sign_out(cx: &mut AsyncApp) -> Result<(), Failure> {
        let Membership::In { plan, .. } = cx.update(Self::membership) else {
            return Ok(());
        };
        let result = plan.sign_out().await;
        let account = plan.account().await.signed_out();
        write(&account, cx).await;
        cx.update(|cx| {
            Self::get(cx).membership = Membership::Out(Some(account));
            cx.refresh_windows();
        });
        result
    }

    /// Who pays for the model, as far as that is known without asking the
    /// system: the plan, where the user has one here and wants that, or the
    /// account of their key.
    pub(crate) fn payer(cx: &mut App) -> Option<Payer> {
        let voice = Self::get(cx);
        if voice.file.settings().plan {
            match &voice.membership {
                Membership::Unknown => return None,
                Membership::In { plan, .. } => return Some(Payer::Plan(plan.clone())),
                Membership::Out(_) => {}
            }
        }
        Self::key(cx).map(Payer::Key)
    }

    /// The same, and the system is asked where that is needed.
    pub(crate) async fn find_payer(cx: &mut AsyncApp) -> Option<Payer> {
        if cx.update(|cx| Self::get(cx).file.settings().plan) {
            Self::find_membership(cx).await;
        }
        if let Some(payer) = cx.update(Self::payer) {
            return Some(payer);
        }
        Self::find_key(cx).await.map(Payer::Key)
    }
}

impl Voice {
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn membership_fixture(provider: Provider, membership: Membership, cx: &mut App) {
        let voice = Self::get(cx);
        (voice.provider, voice.membership) = (provider, membership);
    }
}
