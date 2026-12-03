// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-gnu-shepherd: gnu shepherd component model.
//!
//! Real implementation: shepherds, events, validation, deterministic storage.
//! Replaces the placeholder stub.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shepherd {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub subject: String,
    pub detail: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GnuShepherdError {
    EmptyShepherdName,
    DuplicateShepherd(String),
    EmptyEventSubject,
}

impl fmt::Display for GnuShepherdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyShepherdName => write!(f, "shepherd name must not be empty"),
            Self::DuplicateShepherd(id) => write!(f, "duplicate shepherd {:?}", id),
            Self::EmptyEventSubject => write!(f, "event subject must not be empty"),
        }
    }
}

impl std::error::Error for GnuShepherdError {}

pub struct GnuShepherd {
    pub name: String,
    shepherds: BTreeMap<String, Shepherd>,
    events: BTreeMap<String, Event>,
}

impl GnuShepherd {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            shepherds: BTreeMap::new(),
            events: BTreeMap::new(),
        }
    }

    pub fn add_shepherd(&mut self, item: Shepherd) -> Result<(), GnuShepherdError> {
        if item.name.trim().is_empty() {
            return Err(GnuShepherdError::EmptyShepherdName);
        }
        let id = item.id.clone();
        if self.shepherds.contains_key(&id) {
            return Err(GnuShepherdError::DuplicateShepherd(id.clone()));
        }
        self.shepherds.insert(id, item);
        Ok(())
    }

    pub fn shepherd_count(&self) -> usize {
        self.shepherds.len()
    }

    pub fn get_shepherd(&self, id: &str) -> Option<&Shepherd> {
        self.shepherds.get(id)
    }

    pub fn add_event(&mut self, event: Event) -> Result<(), GnuShepherdError> {
        if event.subject.trim().is_empty() {
            return Err(GnuShepherdError::EmptyEventSubject);
        }
        self.events.insert(event.id.clone(), event);
        Ok(())
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn get_event(&self, id: &str) -> Option<&Event> {
        self.events.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_shepherd(id: &str, name: &str) -> Shepherd {
        Shepherd {
            id: id.into(),
            name: name.into(),
            kind: "default".into(),
            detail: String::new(),
        }
    }

    #[test]
    fn test_create() {
        let m = GnuShepherd::new("GnuShepherd");
        assert_eq!(m.name, "GnuShepherd");
        assert_eq!(m.shepherd_count(), 0);
        assert_eq!(m.event_count(), 0);
    }

    #[test]
    fn test_add_shepherd() {
        let mut m = GnuShepherd::new("GnuShepherd");
        m.add_shepherd(sample_shepherd("a1", "Alpha")).unwrap();
        assert_eq!(m.shepherd_count(), 1);
        assert!(m.get_shepherd("a1").is_some());
    }

    #[test]
    fn test_empty_name_rejected() {
        let mut m = GnuShepherd::new("GnuShepherd");
        assert!(m.add_shepherd(sample_shepherd("x", "   ")).is_err());
    }

    #[test]
    fn test_duplicate_rejected() {
        let mut m = GnuShepherd::new("GnuShepherd");
        m.add_shepherd(sample_shepherd("x", "One")).unwrap();
        assert!(m.add_shepherd(sample_shepherd("x", "Two")).is_err());
    }

    #[test]
    fn test_event_validation() {
        let mut m = GnuShepherd::new("GnuShepherd");
        let bad = Event { id: "e1".into(), subject: "".into(), detail: String::new(), timestamp: 0 };
        assert!(m.add_event(bad).is_err());
        let good = Event { id: "e1".into(), subject: "boot".into(), detail: String::new(), timestamp: 1 };
        m.add_event(good).unwrap();
        assert_eq!(m.event_count(), 1);
    }
}
