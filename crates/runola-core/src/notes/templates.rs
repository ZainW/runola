//! The kinds of meeting notes are written for. Each adds instructions to the base prompt, whose
//! rules (bold for your own words, each point's transcript times, an Action items section) hold
//! for every one. Your own are Markdown files in `~/.config/runola/templates/`:
//! `board-meeting.md` is the template "board-meeting", and its text is the instructions.

use std::path::{Path, PathBuf};

pub const GENERAL: &str = "general";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// What settings and `--template` call it: `general`, `standup`, or a file's name.
    pub id: String,
    pub name: String,
    /// Added to the base prompt. Empty for General.
    pub instructions: String,
    /// From a file in the templates folder.
    pub custom: bool,
}

const BUILT_IN: [(&str, &str, &str); 6] = [
    (GENERAL, "General", ""),
    (
        "one-on-one",
        "1:1",
        "This is a one-on-one. Organise it around what each person raised, feedback given either way, decisions, and follow-ups. Keep personal remarks brief and neutral.",
    ),
    (
        "standup",
        "Standup",
        "This is a standup. Use one section per person, in the order they spoke: what they did, what they'll do next, and anything blocking them, a bullet or two each. A blocker someone took on goes in Action items.",
    ),
    (
        "interview",
        "Interview",
        "This is an interview. Cover the candidate's background, their answers by topic with the concrete examples they gave, the concerns or strengths the interviewers raised (never your own judgement), and the candidate's questions.",
    ),
    (
        "customer-call",
        "Customer call",
        "This is a call with a customer. Cover who they are and their situation, their needs and problems in their own words, objections, what was promised to them, and next steps with dates. Keep numbers such as budget, seats and timelines exact.",
    ),
    (
        "lecture",
        "Lecture",
        "This is a lecture or talk. Follow the order it was taught: key ideas, definitions, examples, and anything the speaker stressed. Audience questions get a section of their own. Action items are only for assignments or reading that was given.",
    ),
];

/// The folder your own templates are read from.
pub fn dir() -> Option<PathBuf> {
    crate::config::Config::path().ok().and_then(|path| path.parent().map(|dir| dir.join("templates")))
}

/// Every template: the built-in ones, then yours by name. One of yours with a built-in one's
/// id replaces it.
pub fn all(dir: Option<&Path>) -> Vec<Template> {
    let mut templates: Vec<Template> = BUILT_IN
        .iter()
        .map(|(id, name, instructions)| Template {
            id: (*id).into(),
            name: (*name).into(),
            instructions: (*instructions).into(),
            custom: false,
        })
        .collect();
    let mut custom: Vec<Template> = dir
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_owned();
            let instructions = std::fs::read_to_string(&path).ok()?.trim().to_owned();
            Some(Template { name: id.clone(), id, instructions, custom: true })
        })
        .collect();
    custom.sort_by_key(|t| t.id.to_lowercase());
    for template in custom {
        match templates.iter_mut().find(|t| t.id.eq_ignore_ascii_case(&template.id)) {
            Some(built_in) => {
                built_in.instructions = template.instructions;
                built_in.custom = true;
            }
            None => templates.push(template),
        }
    }
    templates
}

/// A template by id or name, ignoring case: `standup`, `1:1`, `Customer call`.
pub fn find(name: &str, dir: Option<&Path>) -> Option<Template> {
    let name = name.trim();
    all(dir).into_iter().find(|t| t.id.eq_ignore_ascii_case(name) || t.name.eq_ignore_ascii_case(name))
}

/// The base prompt with a template's instructions added.
pub fn system_prompt(base: &str, template: &Template) -> String {
    if template.instructions.is_empty() {
        return base.to_owned();
    }
    let lead = if template.custom {
        format!("Instructions for this kind of meeting ({}), from the person:", template.name)
    } else {
        format!("The kind of meeting: {}.", template.name)
    };
    format!(
        "{base}\n\n{lead}\n{}\n\nThe rules above still hold: bold only the person's own words, end each bullet with its transcript times in square brackets, and end with `## Action items` when anything was agreed or assigned.",
        template.instructions
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_and_custom_templates_are_found_by_id_or_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("board-meeting.md"), "Note every vote and its count.\n").unwrap();
        std::fs::write(dir.path().join("standup.md"), "Only blockers.").unwrap();
        std::fs::write(dir.path().join("ignored.txt"), "not a template").unwrap();

        let all = all(Some(dir.path()));
        let ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["general", "one-on-one", "standup", "interview", "customer-call", "lecture", "board-meeting"]);
        assert_eq!(find("1:1", Some(dir.path())).unwrap().id, "one-on-one");
        assert_eq!(find("customer call", Some(dir.path())).unwrap().id, "customer-call");
        assert_eq!(find("Board-Meeting", None), None, "only in its folder");
        let board = find("board-meeting", Some(dir.path())).unwrap();
        assert_eq!(board.instructions, "Note every vote and its count.");
        assert_eq!(find("standup", Some(dir.path())).unwrap().instructions, "Only blockers.", "yours replaces it");
    }

    #[test]
    fn every_template_keeps_the_base_rules() {
        let base = "BASE RULES";
        assert_eq!(system_prompt(base, &find(GENERAL, None).unwrap()), base);
        for template in all(None).into_iter().filter(|t| t.id != GENERAL) {
            let prompt = system_prompt(base, &template);
            assert!(prompt.starts_with(base), "{}", template.id);
            assert!(prompt.contains(&template.instructions));
            assert!(prompt.contains("bold only the person's own words") && prompt.contains("## Action items"));
            assert!(prompt.contains("transcript times in square brackets"), "{}", template.id);
        }
    }
}
