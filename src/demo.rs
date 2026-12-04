//! `FEATHER_DEMO_VIEW`: views to open by themselves at startup, for tests
//! and screenshots taken without clicking or typing into the window.
//!
//! The value is a list of items separated by `;`, each a name or
//! `name=value`; see docs/demo-view.md. Anything not understood is skipped
//! with a line on stderr, and Feather starts as usual.

/// The variable read at startup.
pub const VAR: &str = "FEATHER_DEMO_VIEW";

/// What to open, once the window's folder is open.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Demo {
    /// Terminals to start side by side in one tab; 0 for none.
    pub terminals: usize,
    pub sidebar: Option<Sidebar>,
    /// Open Settings, scrolled to this section.
    pub settings: Option<SettingsSection>,
    pub picker: Option<Picker>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sidebar {
    /// The Search tab, with this query run.
    Search(String),
    /// The Git tab, and whether its history is open.
    Git { history: bool },
}

/// A section of Settings, by its heading there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Editor,
    Terminal,
    Git,
    CommandLine,
    Updates,
}

impl SettingsSection {
    /// The heading the section has in Settings.
    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Terminal => "Terminal",
            Self::Git => "Git",
            Self::CommandLine => "Command line",
            Self::Updates => "Updates",
        }
    }
}

/// One of the pickers at the bottom of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Branch,
    Worktree,
}

/// The most terminals `terminal=N` starts.
pub const MAX_TERMINALS: usize = 4;

/// Whether the variable is set to something.
pub fn is_set() -> bool {
    std::env::var_os(VAR).is_some_and(|v| !v.is_empty())
}

/// Reads the variable, logging anything in it that is skipped. `None` when
/// it is unset or empty.
pub fn from_env() -> Option<Demo> {
    let value = std::env::var_os(VAR)?;
    let Some(value) = value.to_str() else {
        log(&format!("{VAR} isn't valid text; ignoring it"));
        return None;
    };
    if value.trim().is_empty() {
        return None;
    }
    let (demo, problems) = parse(value);
    for problem in problems {
        log(&format!("{VAR}: {problem}"));
    }
    Some(demo)
}

/// A line on stderr (or the console Feather was started from).
pub fn log(text: &str) {
    crate::cli::print(&format!("feather: {text}\n"), true);
}

/// Parses the value, returning what it asks for and what was skipped.
pub fn parse(value: &str) -> (Demo, Vec<String>) {
    let mut demo = Demo::default();
    let mut problems = Vec::new();
    for item in value.split(';') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (name, arg) = match item.split_once('=') {
            Some((name, arg)) => (name.trim(), Some(arg.trim())),
            None => (item, None),
        };
        let mut set_sidebar = |sidebar: Sidebar, problems: &mut Vec<String>| {
            if demo.sidebar.is_some() {
                problems.push(format!(
                    "the sidebar shows one tab; '{item}' replaces the one before it"
                ));
            }
            demo.sidebar = Some(sidebar);
        };
        match (name.to_ascii_lowercase().as_str(), arg) {
            ("terminal" | "terminals", None) => demo.terminals = 1,
            ("terminal" | "terminals", Some(n)) => match n.parse::<usize>() {
                Ok(n @ 1..=MAX_TERMINALS) => demo.terminals = n,
                _ => problems.push(format!(
                    "skipping '{item}': give a number of terminals from 1 to {MAX_TERMINALS}"
                )),
            },
            ("search", Some(query)) if !query.is_empty() => {
                set_sidebar(Sidebar::Search(query.to_owned()), &mut problems);
            }
            ("search", _) => {
                problems.push(format!(
                    "skipping '{item}': give the text to search for, as search=text"
                ));
            }
            ("git", None) => set_sidebar(Sidebar::Git { history: false }, &mut problems),
            ("git", Some(arg)) if arg.eq_ignore_ascii_case("history") => {
                set_sidebar(Sidebar::Git { history: true }, &mut problems);
            }
            ("settings", None) => demo.settings = Some(SettingsSection::Appearance),
            ("settings", Some(arg)) => match settings_section(arg) {
                Some(section) => demo.settings = Some(section),
                None => problems.push(format!(
                    "skipping '{item}': the sections are appearance, editor, terminal, git, \
                     command-line and updates"
                )),
            },
            ("picker", Some(arg)) if arg.eq_ignore_ascii_case("branch") => {
                demo.picker = Some(Picker::Branch);
            }
            ("picker", Some(arg)) if arg.eq_ignore_ascii_case("worktree") => {
                demo.picker = Some(Picker::Worktree);
            }
            _ => problems.push(format!("skipping '{item}': not something it can open")),
        }
    }
    (demo, problems)
}

fn settings_section(name: &str) -> Option<SettingsSection> {
    let name = name.to_ascii_lowercase().replace(['-', '_'], " ");
    Some(match name.as_str() {
        "appearance" => SettingsSection::Appearance,
        "editor" => SettingsSection::Editor,
        "terminal" => SettingsSection::Terminal,
        "git" => SettingsSection::Git,
        "command line" => SettingsSection::CommandLine,
        "updates" => SettingsSection::Updates,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_view() {
        let (demo, problems) =
            parse(" terminal=2 ; search=fn main ;settings=Command-Line; picker=branch");
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            demo,
            Demo {
                terminals: 2,
                sidebar: Some(Sidebar::Search("fn main".to_owned())),
                settings: Some(SettingsSection::CommandLine),
                picker: Some(Picker::Branch),
            }
        );

        let (demo, problems) = parse("git=history;terminal;settings;picker=worktree");
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            demo,
            Demo {
                terminals: 1,
                sidebar: Some(Sidebar::Git { history: true }),
                settings: Some(SettingsSection::Appearance),
                picker: Some(Picker::Worktree),
            }
        );
        assert_eq!(
            parse("GIT").0.sidebar,
            Some(Sidebar::Git { history: false })
        );
        // Only the first `=` splits, so a query can have its own.
        assert_eq!(
            parse("search=a=b").0.sidebar,
            Some(Sidebar::Search("a=b".to_owned()))
        );
    }

    #[test]
    fn skips_what_it_does_not_know() {
        let (demo, problems) = parse(
            "terminal=0;terminal=9;terminal=two;search=;settings=colours;picker=tags;git=log;\
             wobble;;",
        );
        assert_eq!(demo, Demo::default());
        assert_eq!(problems.len(), 8, "{problems:?}");
        assert!(problems.iter().all(|p| p.starts_with("skipping '")));

        // The last sidebar tab named wins, saying so.
        let (demo, problems) = parse("search=x;git");
        assert_eq!(demo.sidebar, Some(Sidebar::Git { history: false }));
        assert_eq!(problems.len(), 1);
    }
}
