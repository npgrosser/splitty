//! The desktop apps that are open on a host, beside its daemon. Each has a
//! connection of its own and ends with its app, so nothing about one is kept.
use super::hosts::display;
use super::*;
use splitty_client_core::hub::{desktop_of, machine_of, OpenDesktop};
use splitty_client_core::workspace::{HostPresentation, SourceStatus};

/// Whether the app was closed there, or lets no other device in any more.
pub(super) fn has_closed(host: &HostPresentation) -> bool {
    let reason = host.diagnostic().and_then(|told| told.code());
    host.status() == SourceStatus::Offline && reason == Some("desktop_closed")
}

/// Where a terminal runs that is not on this computer, also in an app there.
pub(super) fn over_ssh(target: &str) -> String {
    format!("SSH · {}", display(machine_of(target)))
}

impl Workspace {
    /// What stands for a host, or for an app that is open on it: the name that
    /// the user gave the host, or its own without the account.
    pub(super) fn host_title(&self, target: &str) -> String {
        let machine = machine_of(target);
        let owner = self.lifecycle_token();
        let alias = owner.and_then(|owner| self.hosts.accepted_alias(owner, machine));
        let own = || machine.rsplit_once('@').map_or(machine, |(_, host)| host);
        let host = display(alias.unwrap_or_else(own));
        match desktop_of(target) {
            Some(_) => format!("Open on {host}"),
            None => host,
        }
    }

    /// Whether nothing is left to come back to. The user may have closed the app,
    /// and may let devices in again later.
    pub(super) fn desktop_has_closed(&self, place: &HostPresentation) -> bool {
        has_closed(place) && self.open_desktop(place.action_target().target()).is_none()
    }

    /// What is left of the Screens at `target` once they are not in this window.
    pub(super) fn what_detaching_leaves(&self, target: &str) -> &'static str {
        let place = self.model.as_ref();
        let place = place.and_then(|model| model.host(model.source_for_target(target)?));
        match desktop_of(target) {
            Some(_) if place.is_some_and(|place| self.desktop_has_closed(place)) => {
                "The app there has closed"
            }
            Some(_) => "Stays open there",
            None => "Keeps running on the host",
        }
    }

    /// The app with this address, while its host names it.
    pub(super) fn open_desktop(&self, address: &str) -> Option<&OpenDesktop> {
        let (model, instance) = (self.model.as_ref()?, desktop_of(address)?);
        let host = model.host(model.source_for_target(machine_of(address))?)?;
        let mut desktops = host.desktops().iter();
        desktops.find(|desktop| desktop.instance == instance)
    }

    /// Leads to what is open there by now, and to the host itself.
    pub(super) fn show_its_host(
        &mut self,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drawer_popover_host().is_none() {
            self.connect_host(window, cx);
        }
        self.popover_show_host(machine_of(address), true, window, cx);
    }

    /// Whether a host names Screens of apps that are open on it.
    pub(super) fn has_desktop_screens(&self, host: &str) -> bool {
        let addresses = self.desktops_on(host);
        let mut open = addresses.iter().filter_map(|it| self.open_desktop(it));
        open.any(|desktop| !desktop.screens.is_empty())
    }

    /// The addresses of those on a host: the ones that it names, then those
    /// with a place in this window, whatever has become of them.
    pub(super) fn desktops_on(&self, host: &str) -> Vec<String> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let named = model.source_for_target(host).and_then(|id| model.host(id));
        let named = named.into_iter().flat_map(HostPresentation::desktops);
        let mut addresses: Vec<_> = named
            .map(|desktop| format!("{host}/{}", desktop.instance))
            .collect();
        for place in model.hosts().map(HostPresentation::action_target) {
            let is_new = !addresses.iter().any(|known| known == place.target());
            if place.is_desktop() && place.machine() == host && is_new {
                addresses.push(place.target().to_owned());
            }
        }
        addresses
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests;
