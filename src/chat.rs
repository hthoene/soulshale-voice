//! What the plugin says in the chat: its name in front, and the same few colours everywhere.

use soulshale_plugin::Text;

/// What a part of a line is; its colour follows from that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    /// A number, a name or a title.
    Value,
    /// A mark between the parts of a line.
    Mark,
    /// What went wrong, or a value that is a problem.
    Error,
}

/// A line of an answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Line(Vec<(Kind, String)>);

impl Line {
    fn part(mut self, kind: Kind, text: impl Into<String>) -> Line {
        self.0.push((kind, text.into()));
        self
    }

    pub(crate) fn text(self, text: impl Into<String>) -> Line {
        self.part(Kind::Text, text)
    }

    pub(crate) fn value(self, text: impl Into<String>) -> Line {
        self.part(Kind::Value, text)
    }

    pub(crate) fn error(self, text: impl Into<String>) -> Line {
        self.part(Kind::Error, text)
    }

    /// The ` · ` before the next part.
    pub(crate) fn dot(self) -> Line {
        self.part(Kind::Mark, " · ")
    }

    /// The line without its colours.
    fn plain(&self) -> String {
        self.0.iter().map(|(_, text)| text.as_str()).collect()
    }
}

/// The name in front of the plugin's messages and their colours (`[chat]` of `config.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) name: String,
    pub(crate) accent: String,
    pub(crate) marks: String,
    pub(crate) text: String,
    pub(crate) values: String,
    pub(crate) errors: String,
}

#[cfg(test)]
impl Default for Look {
    fn default() -> Look {
        Look {
            name: "Voice".to_owned(),
            accent: "#e6b04a".to_owned(),
            marks: "dark_gray".to_owned(),
            text: "gray".to_owned(),
            values: "white".to_owned(),
            errors: "red".to_owned(),
        }
    }
}

/// `text` as `MiniMessage` markup that reads as nothing but this text.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('<', "\\<")
}

impl Look {
    /// The lines of an answer for a player: the name in front of the first one, the others
    /// indented.
    pub(crate) fn answer(&self, lines: &[Line]) -> Vec<Text> {
        self.markup(lines).iter().map(|l| Text::mini(l)).collect()
    }

    /// [`Look::answer`] for the console, without colours.
    pub(crate) fn plain(&self, lines: &[Line]) -> Vec<Text> {
        let plain = lines.iter().enumerate();
        plain
            .map(|(i, line)| {
                let front = match i {
                    0 if self.name.is_empty() => String::new(),
                    0 => format!("{} » ", self.name),
                    _ => "  ".to_owned(),
                };
                Text::plain(front + &line.plain())
            })
            .collect()
    }

    fn markup(&self, lines: &[Line]) -> Vec<String> {
        let colored = |color: &str, text: &str| format!("<{color}>{}</{color}>", escape(text));
        let lines = lines.iter().enumerate();
        lines
            .map(|(i, line)| {
                let mut out = match i {
                    0 if self.name.is_empty() => String::new(),
                    0 => colored(&self.accent, &self.name) + &colored(&self.marks, " » "),
                    _ => "  ".to_owned(),
                };
                for (kind, text) in &line.0 {
                    let color = match kind {
                        Kind::Text => &self.text,
                        Kind::Value => &self.values,
                        Kind::Mark => &self.marks,
                        Kind::Error => &self.errors,
                    };
                    out.push_str(&colored(color, text));
                }
                out
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_carry_the_name_once_and_the_configured_colours() {
        let lines = [
            Line::default().value("Status"),
            Line::default()
                .text("group ")
                .value("a\\<b>")
                .dot()
                .error("off"),
        ];
        let look = Look {
            accent: "#123456".to_owned(),
            ..Look::default()
        };
        assert_eq!(
            look.markup(&lines),
            [
                "<#123456>Voice</#123456><dark_gray> » </dark_gray><white>Status</white>",
                "  <gray>group </gray><white>a\\\\\\<b></white><dark_gray> · </dark_gray><red>off</red>",
            ]
        );
        let nameless = Look {
            name: String::new(),
            ..look
        };
        assert_eq!(nameless.markup(&lines[..1]), ["<white>Status</white>"]);
        assert_eq!(lines[1].plain(), "group a\\<b> · off");
    }
}
