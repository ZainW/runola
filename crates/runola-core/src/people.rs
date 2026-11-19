//! Everyone named across the library: the names given to voices, put together by name. Only
//! names count, never how anyone sounds, so "Dana" in one meeting and "Dana" in another are one
//! person, and "Dana K." another until someone says they are the same.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use crate::action_items::{self, Item, owner_parts};
use crate::overview::{At, Overview};
use crate::store::Meeting;
use crate::stt::YOU;

/// Someone named in at least one meeting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// As the newest meeting spells it.
    pub name: String,
    /// The name reduced to its words, which is what tells people apart.
    pub key: String,
    /// The meetings they were in, by position in the overview, newest first.
    pub meetings: Vec<usize>,
}

impl Person {
    /// Whether an item's owner is this person: their name, or their first name in a meeting
    /// they were in.
    pub fn owns(&self, item: &Item, in_meeting: bool) -> bool {
        let first = self.key.split(' ').next().unwrap_or_default();
        item.owner.as_deref().is_some_and(|owner| {
            owner_parts(owner).iter().any(|part| {
                let part = action_items::key(part);
                part == self.key || (in_meeting && part == first)
            })
        })
    }
}

/// A name that only stands in for one: "Speaker 3", "Unknown", "Me".
pub fn is_placeholder(name: &str) -> bool {
    let key = action_items::key(name);
    let mut words = key.split(' ');
    let first = words.next().unwrap_or_default();
    let numbered = matches!(first, "speaker" | "voice" | "guest" | "participant" | "person")
        && words.next().is_none_or(|n| n.chars().all(|c| c.is_ascii_digit()));
    key.is_empty()
        || numbered
        || matches!(key.as_str(), "me" | "you" | "unknown" | "someone" | "s1" | "s2" | "s3" | "s4")
}

impl Overview {
    /// Everyone named, by name.
    pub fn people(&self) -> Vec<Person> {
        let mut people: Vec<Person> = Vec::new();
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for (e, entry) in self.entries.iter().enumerate() {
            for (id, name) in &entry.speakers {
                // Your own voice is you, wherever you named it.
                if id == YOU || is_placeholder(name) {
                    continue;
                }
                let key = action_items::key(name);
                let at = *by_key.entry(key.clone()).or_insert_with(|| {
                    people.push(Person { name: name.trim().to_string(), key, meetings: Vec::new() });
                    people.len() - 1
                });
                if people[at].meetings.last() != Some(&e) {
                    people[at].meetings.push(e);
                }
            }
        }
        people.sort_by_cached_key(|p| p.name.to_lowercase());
        people
    }

    /// A person's open action items, newest meeting first.
    pub fn open_items_of(&self, person: &Person) -> Vec<At> {
        let mut found = Vec::new();
        for (e, entry) in self.entries.iter().enumerate() {
            let in_meeting = person.meetings.contains(&e);
            for (i, item) in entry.items.iter().enumerate() {
                if !entry.done.get(i).copied().unwrap_or(false) && person.owns(item, in_meeting) {
                    found.push(At { entry: e, item: i });
                }
            }
        }
        found
    }
}

/// Other people who may be the same as `people[index]`: one name is the other's first name, or
/// starts the other ("Dana" and "Dana K.").
pub fn alike(people: &[Person], index: usize) -> Vec<usize> {
    let this = &people[index];
    let first = |p: &Person| p.key.split(' ').next().unwrap_or_default().to_string();
    (0..people.len())
        .filter(|i| *i != index)
        .filter(|i| {
            let other = &people[*i];
            first(other) == first(this)
                && (other.key.starts_with(&this.key)
                    || this.key.starts_with(&other.key)
                    || first(other) == other.key
                    || first(this) == this.key)
        })
        .collect()
}

/// What renaming someone across meetings did.
#[derive(Debug, Default)]
pub struct Renamed {
    /// The meetings changed, and whether their notes now predate the names.
    pub changed: Vec<(String, bool)>,
    /// The meetings that couldn't be changed, and why.
    pub failed: Vec<(String, String)>,
}

/// Renames every voice called `from` (by its words) to `to`, in the meetings `ids` of the
/// library at `root`. Naming someone as another person who is already there puts the two
/// together.
pub fn rename(root: &Path, ids: &[String], from: &str, to: &str) -> Renamed {
    let (from, to) = (action_items::key(from), to.trim().to_string());
    let mut renamed = Renamed::default();
    for id in ids {
        let once = || -> Result<Option<bool>> {
            let mut meeting = Meeting::load(root.join(id))?;
            let mut hit = false;
            meeting.modify(|meta| {
                for (speaker, name) in meta.speakers.iter_mut() {
                    if speaker != YOU && action_items::key(name) == from {
                        *name = to.clone();
                        hit = true;
                    }
                }
            })?;
            Ok(hit.then(|| meeting.notes_predate_names()))
        };
        match once() {
            Ok(Some(predates)) => renamed.changed.push((id.clone(), predates)),
            Ok(None) => {}
            Err(e) => renamed.failed.push((id.clone(), format!("{e:#}"))),
        }
    }
    renamed
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::overview::Entry;

    fn entry(id: &str, day: u32, names: &[(&str, &str)], notes: &str) -> Entry {
        let speakers: BTreeMap<String, String> =
            names.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect();
        let at = format!("2026-11-{day:02}T10:00:00+00:00[UTC]").parse().unwrap();
        Entry::new(id, id, at, 30 * 60_000, speakers, notes)
    }

    #[test]
    fn people_are_told_apart_by_name_and_placeholders_are_left_out() {
        let overview = Overview::new(
            vec![
                entry(
                    "b",
                    9,
                    &[("s1", "Dana"), ("s2", "Speaker 3"), ("you", "Zain")],
                    "## Action items\n- Dana: send the deck\n- Priya: book it\n",
                ),
                entry(
                    "a",
                    2,
                    &[("s1", "dana"), ("s2", "Dana K."), ("s3", "Priya Raman")],
                    "## Action items\n- Dana K.: review\n- Priya: confirm\n",
                ),
            ],
            BTreeSet::new(),
        );
        let people = overview.people();
        let names: Vec<(&str, Vec<usize>)> = people.iter().map(|p| (p.name.as_str(), p.meetings.clone())).collect();
        assert_eq!(names, [("Dana", vec![0, 1]), ("Dana K.", vec![1]), ("Priya Raman", vec![1])]);
        let lines = |person: &Person| -> Vec<String> {
            overview.open_items_of(person).iter().map(|at| overview.entries[at.entry].items[at.item].line()).collect()
        };
        assert_eq!(lines(&people[0]), ["Dana: send the deck"]);
        assert_eq!(lines(&people[1]), ["Dana K.: review"]);
        // First names count only in meetings the person was in.
        assert_eq!(lines(&people[2]), ["Priya: confirm"]);
        assert_eq!(alike(&people, 0), [1]);
        assert_eq!(alike(&people, 1), [0]);
        assert!(alike(&people, 2).is_empty());
        assert!(is_placeholder("Speaker 12") && is_placeholder(" me ") && !is_placeholder("Speakerman"));
    }

    #[test]
    fn renaming_someone_reaches_every_meeting_they_were_in() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(dir.path()).unwrap();
        let mut ids = Vec::new();
        for (day, name) in [(1, "Dana"), (2, "Dana K."), (3, "dana")] {
            let mut m =
                library.create("Sync", format!("2026-11-{day:02}T10:00:00+00:00[UTC]").parse().unwrap()).unwrap();
            m.rename_speaker("s1", name).unwrap();
            m.rename_speaker("s2", "Priya").unwrap();
            ids.push(m.id());
        }
        let renamed = rename(dir.path(), &ids, "Dana", "Dana Kim");
        assert_eq!(renamed.changed.len(), 2);
        assert!(renamed.failed.is_empty());
        let overview = Overview::scan(dir.path(), None).unwrap();
        let names: Vec<(String, usize)> = overview.people().into_iter().map(|p| (p.name, p.meetings.len())).collect();
        assert_eq!(names, [("Dana K.".to_string(), 1), ("Dana Kim".to_string(), 2), ("Priya".to_string(), 3)]);
        // Naming Dana K. as Dana Kim puts the two together.
        rename(dir.path(), &ids, "Dana K.", "Dana Kim");
        let overview = Overview::scan(dir.path(), Some(&overview)).unwrap();
        assert_eq!(overview.people()[0].meetings.len(), 3);
    }
}
