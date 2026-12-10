//! Pure port-reconnection state machine: decides whether to open, keep, or drop a chosen port
//! given the current port list.

use crate::ports::find_port;

/// A chosen port pattern and the currently open port name.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Link {
    /// Requested port name or substring pattern, or `None` when no port is chosen.
    pub wanted: Option<String>,
    /// Name of the currently open port, if any.
    pub open: Option<String>,
}

/// What to do after inspecting the current port list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAction {
    /// Leave the connection as it is.
    Keep,
    /// Open the port with this exact name.
    Open(String),
    /// The open port is no longer listed: close it.
    Lost,
}

impl Link {
    /// Decides what to do given the disambiguated port names listed now.
    #[must_use]
    pub fn check(&self, names: &[String]) -> LinkAction {
        let Some(pattern) = &self.wanted else {
            return LinkAction::Keep;
        };
        match &self.open {
            Some(open) if names.contains(open) => LinkAction::Keep,
            Some(_) => LinkAction::Lost,
            None => find_port(names, pattern)
                .map_or(LinkAction::Keep, |n| LinkAction::Open(n.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_port_is_opened_when_listed_lost_when_not_and_opened_again_when_back() {
        let mut link = Link {
            wanted: Some("synth".into()),
            open: None,
        };
        assert_eq!(link.check(&names(&["Other"])), LinkAction::Keep);
        assert_eq!(
            link.check(&names(&["Other", "USB Synth"])),
            LinkAction::Open("USB Synth".into())
        );
        link.open = Some("USB Synth".into());
        assert_eq!(link.check(&names(&["USB Synth"])), LinkAction::Keep);
        assert_eq!(link.check(&names(&["Other"])), LinkAction::Lost);
        link.open = None;
        assert_eq!(link.check(&names(&[])), LinkAction::Keep);
        assert_eq!(
            link.check(&names(&["USB Synth"])),
            LinkAction::Open("USB Synth".into())
        );
    }

    #[test]
    fn nothing_chosen_does_nothing() {
        let link = Link::default();
        assert_eq!(link.check(&names(&["Any"])), LinkAction::Keep);
    }

    #[test]
    fn an_open_port_is_kept_while_listed_even_if_another_matches_better() {
        let link = Link {
            wanted: Some("Synth".into()),
            open: Some("USB Synth".into()),
        };
        assert_eq!(
            link.check(&names(&["Synth", "USB Synth"])),
            LinkAction::Keep
        );
    }
}
