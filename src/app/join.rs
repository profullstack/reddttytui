//! "Join groups": suggestions first, then type to filter, like Reddit's
//! community search. Enter joins, → opens, Esc closes.

use crate::app::compose::LineInput;
use crate::providers::GroupInfo;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JoinGroupsModal {
    pub query: LineInput,
    pub results: Vec<GroupInfo>,
    pub selected: usize,
    /// The request whose answer we are waiting for (older answers are
    /// dropped).
    pub loading: Option<u64>,
    pub error: Option<String>,
}

impl JoinGroupsModal {
    pub fn move_by(&mut self, delta: isize) {
        if self.results.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.results.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
    }

    pub fn current(&self) -> Option<&GroupInfo> {
        self.results.get(self.selected)
    }

    /// New results for the current query; keep the selection on screen.
    pub fn set_results(&mut self, results: Vec<GroupInfo>) {
        self.results = results;
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
        self.loading = None;
        self.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str) -> GroupInfo {
        GroupInfo {
            name: name.into(),
            description: String::new(),
            kind: "group".into(),
            threads: 0,
            joined: false,
        }
    }

    #[test]
    fn selection_wraps_and_survives_shorter_results() {
        let mut m = JoinGroupsModal::default();
        m.set_results(vec![group("a.b"), group("c.d"), group("e.f")]);
        m.move_by(-1);
        assert_eq!(m.selected, 2);
        m.set_results(vec![group("a.b")]);
        assert_eq!(m.selected, 0);
        assert_eq!(m.current().unwrap().name, "a.b");
    }
}
