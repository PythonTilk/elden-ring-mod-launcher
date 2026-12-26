//! Editing `ersc_settings.ini` without disturbing its comments or layout.
//!
//! Seamless Co-op's documentation warns against deleting lines, so this keeps
//! the file as text and only replaces the part after `=`.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// Settings that belong to one player and must never travel in a session key.
const PERSONAL_SECTIONS: [&str; 2] = ["SAVE", "LANGUAGE"];
const PERSONAL_KEYS: [&str; 5] = [
    "overhead_player_display",
    "skip_splash_screens",
    "default_boot_master_volume",
    "save_file_extension",
    "mod_language_override",
];
pub const PASSWORD_KEY: &str = "cooppassword";

/// One `key = value` line together with the section it stands in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub section: String,
    pub key: String,
    pub value: String,
}

impl Setting {
    /// Whether everyone in the session should have the same value.
    pub fn is_shared(&self) -> bool {
        !PERSONAL_SECTIONS
            .iter()
            .any(|section| section.eq_ignore_ascii_case(&self.section))
            && !PERSONAL_KEYS
                .iter()
                .any(|key| key.eq_ignore_ascii_case(&self.key))
    }

    pub fn is_password(&self) -> bool {
        self.key.eq_ignore_ascii_case(PASSWORD_KEY)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ini {
    text: String,
}

/// A parsed line, borrowing from the file's text.
enum Line<'a> {
    Section(&'a str),
    Pair { key: &'a str, value: &'a str },
    Comment(&'a str),
    Other,
}

fn parse_line(line: &str) -> Line<'_> {
    let trimmed = line.trim_start_matches('\u{feff}').trim();
    if let Some(comment) = trimmed.strip_prefix([';', '#']) {
        Line::Comment(comment.trim())
    } else if let Some(section) = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        Line::Section(section.trim())
    } else if let Some((key, value)) = trimmed.split_once('=') {
        Line::Pair {
            key: key.trim(),
            value: value.trim(),
        }
    } else {
        Line::Other
    }
}

impl Ini {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn settings(&self) -> Vec<Setting> {
        self.settings_with_help()
            .into_iter()
            .map(|(setting, _)| setting)
            .collect()
    }

    /// Every setting with the comment that stands directly above it.
    pub fn settings_with_help(&self) -> Vec<(Setting, String)> {
        let mut section = String::new();
        let mut help = String::new();
        let mut found = Vec::new();
        for line in self.text.lines() {
            match parse_line(line) {
                Line::Section(name) => {
                    name.clone_into(&mut section);
                    help.clear();
                }
                Line::Comment(text) => {
                    if !help.is_empty() {
                        help.push(' ');
                    }
                    help.push_str(text);
                }
                Line::Pair { key, value } => found.push((
                    Setting {
                        section: section.clone(),
                        key: key.to_owned(),
                        value: value.to_owned(),
                    },
                    std::mem::take(&mut help),
                )),
                Line::Other => help.clear(),
            }
        }
        found
    }

    pub fn password(&self) -> Option<String> {
        self.settings()
            .into_iter()
            .find(Setting::is_password)
            .map(|setting| setting.value)
            .filter(|value| !value.is_empty())
    }

    /// Replaces the value of an existing setting. Returns `false` when the
    /// file has no such setting, in which case nothing is changed.
    pub fn set(&mut self, section: &str, key: &str, value: &str) -> Result<bool> {
        if value.chars().any(char::is_control) {
            bail!("the value for {key} contains a line break or control character");
        }
        let mut current = "";
        let mut target = None;
        let mut offset = 0;
        for raw in self.text.split_inclusive('\n') {
            match parse_line(raw) {
                Line::Section(name) => current = name,
                Line::Pair { key: found, .. }
                    if current.eq_ignore_ascii_case(section) && found.eq_ignore_ascii_case(key) =>
                {
                    let equals = raw.find('=').expect("a pair always contains '='");
                    let line_end = raw.trim_end_matches(['\r', '\n']).len();
                    target = Some(offset + equals + 1..offset + line_end);
                    break;
                }
                _ => {}
            }
            offset += raw.len();
        }
        let Some(range) = target else {
            return Ok(false);
        };
        self.text
            .replace_range(range, &format!(" {}", value.trim()));
        Ok(true)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = "[GAMEPLAY]\r\n\
; Invaders are other players.  0=FALSE  1=TRUE\r\n\
allow_invaders = 1\r\n\
; 0 = Normal | 1 = None\r\n\
overhead_player_display = 0\r\n\
\r\n\
[SCALING]\r\n\
; Amount of enemy health (%) per player\r\n\
enemy_health_scaling = 35\r\n\
\r\n\
[PASSWORD]\r\n\
; Session password\r\n\
cooppassword = \r\n\
\r\n\
[SAVE]\r\n\
save_file_extension = co2\r\n";

    #[test]
    fn set_changes_only_the_value() {
        let mut ini = Ini::new(SAMPLE);
        assert!(ini.set("SCALING", "enemy_health_scaling", "50").unwrap());
        assert_eq!(
            ini.as_str(),
            SAMPLE.replace("enemy_health_scaling = 35", "enemy_health_scaling = 50")
        );
    }

    #[test]
    fn set_fills_an_empty_value() {
        let mut ini = Ini::new(SAMPLE);
        assert_eq!(ini.password(), None);
        ini.set("PASSWORD", "cooppassword", "a = b; c").unwrap();
        assert_eq!(ini.password().as_deref(), Some("a = b; c"));
        assert!(ini.as_str().contains("[SAVE]\r\nsave_file_extension = co2"));
    }

    #[test]
    fn set_reports_a_missing_setting() {
        let mut ini = Ini::new(SAMPLE);
        assert!(!ini.set("SCALING", "allow_invaders", "0").unwrap());
        assert_eq!(ini.as_str(), SAMPLE);
    }

    #[test]
    fn set_refuses_to_inject_lines() {
        let mut ini = Ini::new(SAMPLE);
        assert!(
            ini.set("PASSWORD", "cooppassword", "x\r\nother = 1")
                .is_err()
        );
        assert_eq!(ini.as_str(), SAMPLE);
    }

    #[test]
    fn personal_settings_are_not_shared() {
        let shared: Vec<_> = Ini::new(SAMPLE)
            .settings()
            .into_iter()
            .filter(Setting::is_shared)
            .map(|setting| setting.key)
            .collect();
        assert_eq!(
            shared,
            ["allow_invaders", "enemy_health_scaling", "cooppassword"]
        );
    }

    #[test]
    fn help_comes_from_the_comment_above() {
        let settings = Ini::new(SAMPLE).settings_with_help();
        assert_eq!(settings[2].1, "Amount of enemy health (%) per player");
        assert_eq!(settings[4].1, "");
    }

    #[test]
    fn last_line_without_newline_can_be_set() {
        let mut ini = Ini::new("[PASSWORD]\ncooppassword =");
        ini.set("password", "COOPPASSWORD", "x").unwrap();
        assert_eq!(ini.as_str(), "[PASSWORD]\ncooppassword = x");
    }
}
