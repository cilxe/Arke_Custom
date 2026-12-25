// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Plugin patch (arke-conflict-default): what a copy or move does when a name is already taken
//! in the destination, without asking each time.
//!
//! This module is deliberately self-contained so the patch can be re-applied on top of a newer
//! Arke: the setting's type and the whole decision live here, and the rest of the patch is a
//! field in `Settings`, a row in Settings, and passing the value to
//! [`super::conflicts::settle_with_user`].
//!
//! [`ConflictDefault::Ask`] is the default and is exactly Arke's stock behavior: the dialog
//! lists every conflict. Any other value settles, on its own, every conflict that allows that
//! choice; a conflict that does not allow it (Replace for a file against a folder or a link,
//! say) is still asked about in the dialog, and nothing is replaced, renamed or skipped
//! silently beyond what the chosen value allows.

use super::conflicts::{Choice, Conflict};

/// The setting `conflict_default`: how name conflicts of a copy or move are settled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConflictDefault {
    /// Ask in the dialog every time (Arke's stock behavior).
    #[default]
    Ask,
    /// Replace every item that may be replaced; ask about the rest.
    Replace,
    /// Keep both (the incoming item lands under a free name) without asking.
    KeepBoth,
    /// Skip every conflicting item without asking.
    Skip,
}

impl ConflictDefault {
    /// The choice this setting makes for `conflict` on its own, or `None` when the user must
    /// still be asked: the setting is [`Self::Ask`], or the conflict does not allow the choice
    /// (Replace where replacing isn't offered).
    pub(crate) fn choice_for(self, conflict: &Conflict) -> Option<Choice> {
        let choice = match self {
            Self::Ask => return None,
            Self::Replace => Choice::Replace,
            Self::KeepBoth => Choice::KeepBoth,
            Self::Skip => Choice::Skip,
        };
        conflict.allows(choice).then_some(choice)
    }

    /// One slot per conflict: the choice this setting settles by itself, `None` where the
    /// dialog must still ask.
    pub(crate) fn preset(self, conflicts: &[Conflict]) -> Vec<Option<Choice>> {
        conflicts.iter().map(|c| self.choice_for(c)).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use super::super::conflicts::Side;
    use super::*;

    fn conflict(replaceable: bool) -> Conflict {
        let side = Side {
            is_dir: false,
            size: 1,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(10)),
        };
        Conflict {
            source: PathBuf::from(r"C:\src\a.txt"),
            rel: Arc::from("a.txt"),
            incoming: side,
            existing: side,
            replaceable,
        }
    }

    /// Ask settles nothing by itself, so the dialog asks about everything, as stock Arke does.
    #[test]
    fn ask_asks_about_everything() {
        assert_eq!(ConflictDefault::default(), ConflictDefault::Ask);
        assert_eq!(
            ConflictDefault::Ask.preset(&[conflict(true), conflict(false)]),
            [None, None]
        );
    }

    /// Replace, Keep both and Skip settle every conflict that allows them; Replace still asks
    /// where replacing isn't offered (a file against a folder or a link).
    #[test]
    fn a_chosen_default_settles_what_it_may() {
        let conflicts = [conflict(true), conflict(false)];
        assert_eq!(
            ConflictDefault::Replace.preset(&conflicts),
            [Some(Choice::Replace), None]
        );
        assert_eq!(
            ConflictDefault::KeepBoth.preset(&conflicts),
            [Some(Choice::KeepBoth), Some(Choice::KeepBoth)]
        );
        assert_eq!(
            ConflictDefault::Skip.preset(&conflicts),
            [Some(Choice::Skip), Some(Choice::Skip)]
        );
    }

    /// The stored names are the setting's values in `settings.json`.
    #[test]
    fn stored_names_round_trip() {
        for (value, stored) in [
            (ConflictDefault::Ask, "\"ask\""),
            (ConflictDefault::Replace, "\"replace\""),
            (ConflictDefault::KeepBoth, "\"keep_both\""),
            (ConflictDefault::Skip, "\"skip\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), stored);
            assert_eq!(
                serde_json::from_str::<ConflictDefault>(stored).unwrap(),
                value
            );
        }
    }
}
