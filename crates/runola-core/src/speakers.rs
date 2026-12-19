//! Guessing who the voices are from what was said. People introduce themselves ("I'm Priya"),
//! and greet, thank and hand over to each other by name ("Thanks, Glenn", "Hi Zain, how are
//! you?"). The person named is then usually the one who speaks next, or the one who just did.
//!
//! Only the transcript is read, on this machine. The guesses are offered, never applied.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::stt::{Segment, YOU};

/// A name the transcript suggests for one voice, and the line that suggested it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    pub name: String,
    /// The words that gave it away, as they were said.
    pub line: String,
    /// The speaker id of whoever said them.
    pub said_by: String,
    pub at_ms: u64,
}

impl Guess {
    /// Whether they said it about themselves ("I'm Priya") rather than someone saying it to them.
    pub fn introduced(&self, speaker: &str) -> bool {
        self.said_by == speaker
    }
}

/// How far apart two lines can be and still be one exchange: a greeting and its answer.
const EXCHANGE_MS: u64 = 20_000;

/// Saying your own name counts for more than being called it: "Hi Glenn" may be said to the
/// room just before someone else answers. "My name is" can only be followed by a name; "I'm"
/// and "it's" can be followed by plenty else ("I'm German", "it's Jira"), so they count for less.
const NAMED: f32 = 3.0;
const INTRODUCED: f32 = 2.0;
const ADDRESSED: f32 = 1.0;
const NEARBY: f32 = 0.5;

/// The best guess for each voice besides you that hasn't been named yet, by speaker id. A name
/// goes to one voice at most, the one the transcript points at most strongly, and a single
/// clear mention is enough. `named` holds the names already given, which are not offered again.
pub fn guess_names(segments: &[Segment], named: &BTreeMap<String, String>) -> BTreeMap<String, Guess> {
    // Every line split into words once, for both passes below.
    let said: Vec<Vec<Word<'_>>> = segments.iter().map(|s| words(&s.text)).collect();
    let lowercase = lowercase_words(&said);
    let given: HashSet<String> = named.values().map(|name| name.trim().to_lowercase()).collect();
    let mut votes: HashMap<(String, String), Vote> = HashMap::new();
    let mut cast = |speaker: &str, mention: &Mention, weight: f32, segment: &Segment| {
        if named.contains_key(speaker) || given.contains(&mention.name.to_lowercase()) {
            return;
        }
        let vote = votes.entry((speaker.to_owned(), mention.name.to_lowercase())).or_default();
        vote.score += weight;
        if weight > vote.best {
            vote.best = weight;
            vote.guess = Some(Guess {
                name: mention.name.clone(),
                line: segment.text.clone(),
                said_by: segment.speaker.clone(),
                at_ms: segment.start_ms,
            });
        }
    };
    for (i, segment) in segments.iter().enumerate() {
        for mention in mentions(&said[i], &lowercase) {
            if let Some(weight) = mention.introduced {
                cast(&segment.speaker, &mention, weight, segment);
                continue;
            }
            // Whoever says a name is not who it names.
            cast(&segment.speaker, &mention, -ADDRESSED, segment);
            let next = segments[i + 1..]
                .iter()
                .find(|s| s.speaker != segment.speaker)
                .filter(|s| s.start_ms <= segment.end_ms + EXCHANGE_MS);
            let previous = segments[..i]
                .iter()
                .rev()
                .find(|s| s.speaker != segment.speaker)
                .filter(|s| s.end_ms + EXCHANGE_MS >= segment.start_ms);
            // Thanks go to whoever just spoke; a greeting or a question to whoever answers.
            let (next_weight, previous_weight) = if mention.thanks { (NEARBY, ADDRESSED) } else { (ADDRESSED, NEARBY) };
            if let Some(next) = next {
                cast(&next.speaker, &mention, next_weight, segment);
            }
            if let Some(previous) = previous {
                cast(&previous.speaker, &mention, previous_weight, segment);
            }
        }
    }

    let mut ranked: Vec<_> = votes.into_iter().filter(|(_, vote)| vote.score >= ADDRESSED).collect();
    // Strongest first; ties broken by name and speaker so the same transcript always gives the same answer.
    ranked.sort_by(|((sa, na), a), ((sb, nb), b)| b.score.total_cmp(&a.score).then(na.cmp(nb)).then(sa.cmp(sb)));
    let (mut placed, mut taken) = (BTreeMap::new(), HashSet::new());
    for ((speaker, name), vote) in ranked {
        if placed.contains_key(&speaker) || taken.contains(&name) {
            continue;
        }
        taken.insert(name);
        placed.insert(speaker, vote.guess.expect("a vote with a positive score has a guess"));
    }
    // You are the microphone, already named; a name that points at you is only kept from the others.
    placed.remove(YOU);
    placed
}

#[derive(Default)]
struct Vote {
    score: f32,
    /// The weight of the strongest mention so far, and the guess it made.
    best: f32,
    guess: Option<Guess>,
}

/// A name said in a line.
#[derive(Debug, PartialEq)]
struct Mention {
    name: String,
    /// "I'm Priya": the speaker's own name, and how surely it is one.
    introduced: Option<f32>,
    /// "Thanks, Glenn": most likely the person who just spoke.
    thanks: bool,
}

/// A word as said, with the punctuation around it set apart.
struct Word<'a> {
    bare: &'a str,
    lower: Cow<'a, str>,
    /// Followed by a comma or a sentence's end.
    comma: bool,
    stop: bool,
}

impl Word<'_> {
    fn capitalised(&self) -> bool {
        self.bare.chars().next().is_some_and(char::is_uppercase)
    }
}

fn words(text: &str) -> Vec<Word<'_>> {
    text.split_whitespace()
        .filter_map(|token| {
            let bare = token.trim_matches(|c: char| !c.is_alphanumeric());
            if bare.is_empty() {
                return None;
            }
            let after = &token[token.find(bare).expect("trimmed from the token") + bare.len()..];
            Some(Word {
                bare,
                lower: lowercase(bare),
                comma: after.contains(','),
                stop: after.contains(['.', '!', '?', ';', ':']),
            })
        })
        .collect()
}

/// A word in lowercase, with a typographic apostrophe made plain so "I’m" is "i'm".
fn lowercase(word: &str) -> Cow<'_, str> {
    if word.is_ascii() {
        return if word.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(word.to_ascii_lowercase())
        } else {
            Cow::Borrowed(word)
        };
    }
    let lower = word.to_lowercase();
    Cow::Owned(if lower.contains('’') { lower.replace('’', "'") } else { lower })
}

/// Every word the transcript ever says in lowercase. A capitalised word found here as well is
/// most likely starting a sentence, not naming anyone: "Great", "Right", "Sure".
fn lowercase_words<'a>(said: &'a [Vec<Word<'a>>]) -> HashSet<&'a str> {
    said.iter()
        .flatten()
        .filter(|w| w.bare.chars().next().is_some_and(char::is_lowercase))
        .map(|w| w.lower.as_ref())
        .collect()
}

/// Words that open a greeting, a thank-you or a hand-over, so a name may follow.
const GREETINGS: &[&[&str]] = &[
    &["hi"],
    &["hey"],
    &["hello"],
    &["morning"],
    &["good", "morning"],
    &["good", "afternoon"],
    &["evening"],
    &["welcome"],
    &["bye"],
    &["see", "you"],
    &["nice", "to", "meet", "you"],
    &["over", "to", "you"],
    &["go", "ahead"],
    &["sorry"],
];
const THANKS: &[&[&str]] = &[&["thanks"], &["thank", "you"], &["cheers"], &["great", "point"]];
/// What people say before their own name.
const INTRODUCTIONS: &[&[&str]] = &[&["my", "name", "is"], &["my", "name's"], &["call", "me"]];
/// What people often say before their own name, but also before much else. Only counted as
/// they start to speak: "Hi, this is Glenn", "Hey, it's Dana", "Morning, I'm Corin".
const MAYBE_INTRODUCTIONS: &[&[&str]] = &[&["i'm"], &["i", "am"], &["this", "is"], &["it's"]];

/// The first word of every phrase above, so a word that starts none is passed over quickly.
const PHRASE_STARTS: &[&str] = &[
    "hi", "hey", "hello", "morning", "good", "evening", "welcome", "bye", "see", "nice", "over", "go", "sorry",
    "thanks", "thank", "cheers", "great", "my", "call", "i'm", "i", "this", "it's",
];

/// Capitalised words that are not anybody's name.
const NOT_NAMES: &[&str] = &[
    "i",
    "i'm",
    "i'll",
    "i've",
    "i'd",
    "you",
    "everyone",
    "everybody",
    "all",
    "guys",
    "folks",
    "team",
    "y'all",
    "there",
    "again",
    "man",
    "dude",
    "mate",
    "buddy",
    "sir",
    "ma'am",
    "madam",
    "so",
    "okay",
    "ok",
    "yes",
    "yeah",
    "no",
    "well",
    "and",
    "but",
    "or",
    "hey",
    "hi",
    "hello",
    "thanks",
    "thank",
    "both",
    "sorry",
    "please",
    "today",
    "tomorrow",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "god",
    "lord",
    "people",
    "friends",
    "ladies",
    "gentlemen",
    "gang",
    "boss",
    "chat",
    "bye",
    "goodbye",
    "morning",
    "afternoon",
    "evening",
    "night",
    "back",
    "too",
    "for",
    "much",
    "very",
    "the",
    "a",
    "an",
    "it",
    "that",
    "this",
    "what",
    "who",
    "here",
    "now",
    "then",
    "just",
    "actually",
    "really",
    "right",
    "sure",
    "great",
    "good",
    "fine",
    "cool",
    "nice",
    "awesome",
    "perfect",
    "exactly",
    "anyway",
    "um",
    "uh",
    "oh",
    "ah",
    "hmm",
    "mm",
    "not",
    "glad",
    "happy",
    "going",
    "gonna",
    "still",
    "also",
    "late",
    "english",
    "american",
    "british",
    "canadian",
    "australian",
    "german",
    "french",
    "spanish",
    "italian",
    "dutch",
    "indian",
    "chinese",
    "japanese",
    "european",
    "zoom",
    "slack",
    "google",
    "teams",
    "meet",
    "jira",
    "linear",
    "github",
    "notion",
    "figma",
    "excel",
    "microsoft",
    "apple",
    "amazon",
    "aws",
];

/// The names one line says, and how it says them.
fn mentions(words: &[Word<'_>], lowercase: &HashSet<&str>) -> Vec<Mention> {
    let mut found: Vec<Mention> = Vec::new();
    let mut push = |mention: Mention| {
        if !found.iter().any(|m| m.name.eq_ignore_ascii_case(&mention.name)) {
            found.push(mention);
        }
    };
    // The phrase is said at `at`, in one breath with whatever follows it: "Hi. Great to see
    // you" greets nobody called Great.
    // How many words into its sentence a word is.
    let into_sentence = |at: usize| words[..at].iter().rev().take_while(|w| !w.stop).count();
    let starts = |at: usize, phrase: &[&str]| {
        phrase.iter().enumerate().all(|(i, p)| words.get(at + i).is_some_and(|w| w.lower == *p))
            && words[at..at + phrase.len()].iter().all(|w| !w.stop)
    };
    for at in 0..words.len() {
        // Most words start no phrase at all; looking at each list is the costly part.
        if !PHRASE_STARTS.contains(&words[at].lower.as_ref()) {
            continue;
        }
        for (phrases, introduced, thanks) in [
            (INTRODUCTIONS, Some(NAMED), false),
            (MAYBE_INTRODUCTIONS, Some(INTRODUCED), false),
            (GREETINGS, None, false),
            (THANKS, None, true),
        ] {
            for phrase in phrases {
                if !starts(at, phrase) {
                    continue;
                }
                if std::ptr::eq(phrases, MAYBE_INTRODUCTIONS) && into_sentence(at) > 2 {
                    continue;
                }
                if let Some(name) = name_at(words, at + phrase.len(), lowercase, false) {
                    push(Mention { name, introduced, thanks });
                }
            }
        }
    }
    // "Glenn, can you take that?" and "What do you think, Glenn?"
    for at in 0..words.len() {
        if words[at].comma
            && into_sentence(at) == 0
            && let Some(name) = name_at(words, at, lowercase, true)
        {
            push(Mention { name, introduced: None, thanks: false });
        }
    }
    for at in 1..words.len() {
        if words[at - 1].comma
            && words[at].stop
            && let Some(name) = name_at(words, at, lowercase, true)
        {
            push(Mention { name, introduced: None, thanks: false });
        }
    }
    // "Glenn here."
    if words.len() >= 2
        && words[1].lower == "here"
        && words[0].capitalised()
        && !words[0].comma
        && let Some(name) = name_at(words, 0, lowercase, true)
    {
        push(Mention { name, introduced: Some(NAMED), thanks: false });
    }
    found
}

/// The name starting at `at`, if there is one: one or two capitalised words. `strict` is for
/// places where a capital may only mean a sentence starts, so a word seen lowercase elsewhere
/// doesn't count either.
fn name_at(words: &[Word<'_>], at: usize, lowercase: &HashSet<&str>, strict: bool) -> Option<String> {
    let is_name = |w: &Word<'_>| {
        w.capitalised()
            && w.bare.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'))
            && w.bare.chars().count() >= 2
            && !NOT_NAMES.contains(&w.lower.as_ref())
            && !(strict && lowercase.contains(w.lower.as_ref()))
    };
    let first = words.get(at).filter(|w| is_name(w))?;
    let mut name = first.bare.to_owned();
    if !first.comma
        && !first.stop
        && let Some(second) = words.get(at + 1).filter(|w| is_name(w) && !lowercase.contains(w.lower.as_ref()))
    {
        name = format!("{name} {}", second.bare);
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(speaker: &str, start_s: u64, text: &str) -> Segment {
        Segment { speaker: speaker.into(), start_ms: start_s * 1000, end_ms: start_s * 1000 + 3000, text: text.into() }
    }

    fn names(segments: &[Segment]) -> Vec<(String, String)> {
        guess_names(segments, &BTreeMap::new()).into_iter().map(|(speaker, guess)| (speaker, guess.name)).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn a_greeting_names_whoever_answers() {
        let transcript = [
            said("s1", 0, "Hi, Zain, how are you?"),
            said("s2", 4, "Good, thanks. Glad we could find a time."),
            said("s1", 9, "Me too."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s2", "Zain")]));
        let guess = &guess_names(&transcript, &BTreeMap::new())["s2"];
        assert_eq!((guess.said_by.as_str(), guess.line.as_str()), ("s1", "Hi, Zain, how are you?"));
        assert!(!guess.introduced("s2"));
    }

    #[test]
    fn people_who_introduce_themselves_are_believed_over_a_greeting() {
        let transcript = [
            said("s1", 0, "Hey Glenn, you're on mute I think."),
            said("s2", 5, "Sorry about that. I'm Corin, Glenn couldn't make it."),
            said("s3", 12, "Hi everyone, this is Priya Raman from finance."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s2", "Corin"), ("s3", "Priya Raman")]));
        assert!(guess_names(&transcript, &BTreeMap::new())["s2"].introduced("s2"));
    }

    #[test]
    fn thanks_go_to_whoever_just_spoke() {
        let transcript = [
            said("s1", 0, "The margin holds at twelve dollars."),
            said("s2", 6, "Thanks, Marcus. Next up is the Hamburg pilot."),
            said("s3", 10, "From our side SSO is required."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s1", "Marcus")]));
    }

    #[test]
    fn a_question_by_name_points_at_the_answer() {
        let transcript = [
            said("s1", 0, "What do you think, Jonas?"),
            said("s2", 3, "Twenty seats would be enough for a pilot."),
            said("s1", 8, "Aleks, can you check that with security?"),
            said("s3", 12, "I can do that."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s2", "Jonas"), ("s3", "Aleks")]));
    }

    #[test]
    fn a_name_said_to_you_is_not_handed_to_anyone_else() {
        let transcript =
            [said("s1", 0, "Hi Zain, can you hear me?"), said(YOU, 3, "Yes, loud and clear."), said("s1", 8, "Great.")];
        assert!(guess_names(&transcript, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn capitals_that_only_start_a_sentence_are_not_names() {
        let transcript = [
            said("s1", 0, "Hi. Great to see you all."),
            said("s2", 3, "Thanks. Right, so where were we?"),
            said("s1", 8, "Hey everyone, the right thing is to ship. Sure, that's great."),
            said("s2", 12, "Thank you, Friday it is."),
            said("s3", 15, "I'm Not sure, okay?"),
        ];
        assert_eq!(names(&transcript), pairs(&[]), "{:?}", guess_names(&transcript, &BTreeMap::new()));
    }

    #[test]
    fn a_thing_after_its_is_not_believed_over_a_greeting() {
        let transcript = [
            said("s1", 0, "Hey Glenn, which tracker are we on?"),
            said("s2", 4, "Yeah, it's Jira. I'm German, so bear with my accent."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s2", "Glenn")]));
    }

    #[test]
    fn names_already_given_are_left_alone_and_not_offered_again() {
        let transcript = [
            said("s1", 0, "What do you think, Jonas?"),
            said("s2", 3, "Twenty seats would do."),
            said("s1", 8, "Thanks, Jonas. Marcus, anything from you?"),
            said("s3", 11, "Nothing from me."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s2", "Jonas"), ("s3", "Marcus")]));
        let named = BTreeMap::from([("s2".to_string(), "Marcus".to_string())]);
        let left: Vec<_> = guess_names(&transcript, &named).into_iter().map(|(id, g)| (id, g.name)).collect();
        assert_eq!(left, pairs(&[]), "s2 is named, and Marcus is taken");
    }

    #[test]
    fn far_apart_lines_are_not_an_exchange() {
        let transcript = [said("s1", 0, "Hi Glenn, are you there?"), said("s2", 300, "Sorry, I was away.")];
        assert!(guess_names(&transcript, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn the_strongest_evidence_wins_when_two_voices_want_one_name() {
        let transcript = [
            said("s1", 0, "Hi Dana."),
            said("s2", 2, "Hi! Good to be here."),
            said("s3", 5, "Hey, it's Dana, sorry I'm late."),
        ];
        assert_eq!(names(&transcript), pairs(&[("s3", "Dana")]));
    }

    #[test]
    fn every_phrase_starts_with_a_word_that_is_looked_at() {
        for list in [GREETINGS, THANKS, INTRODUCTIONS, MAYBE_INTRODUCTIONS] {
            for phrase in list {
                assert!(PHRASE_STARTS.contains(&phrase[0]), "\"{}\" would never be tried", phrase.join(" "));
            }
        }
    }
}
