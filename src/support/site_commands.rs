//! Splits a typed command line into arguments, and reads a Site's `list` output, for the Commands page.

use serde::Serialize;

/// Commands that can't run from the Commands page: `serve` would start a second web server.
const REFUSED: [&str; 1] = ["serve"];

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum LineError {
    #[error("A quote is never closed.")]
    UnclosedQuote,
    #[error("Start with the name of a command, such as migrate:status.")]
    NoCommand,
    #[error("`{0}` can't run here.")]
    Refused(String),
}

/// The arguments in a command line, split the way a shell would, with '…', "…" and \ quoting.
pub fn arguments(line: &str) -> Result<Vec<String>, LineError> {
    let mut arguments = Vec::new();
    let mut current: Option<String> = None;
    let mut chars = line.chars();

    while let Some(char) = chars.next() {
        match char {
            ' ' | '\t' | '\n' | '\r' => {
                if let Some(argument) = current.take() {
                    arguments.push(argument);
                }
            }
            '\'' => {
                let argument = current.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(char) => argument.push(char),
                        None => return Err(LineError::UnclosedQuote),
                    }
                }
            }
            '"' => {
                let argument = current.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(next @ ('"' | '\\')) => argument.push(next),
                            Some(next) => {
                                argument.push('\\');
                                argument.push(next);
                            }
                            None => return Err(LineError::UnclosedQuote),
                        },
                        Some(char) => argument.push(char),
                        None => return Err(LineError::UnclosedQuote),
                    }
                }
            }
            '\\' => {
                let argument = current.get_or_insert_with(String::new);
                if let Some(next) = chars.next() {
                    argument.push(next);
                }
            }
            char => current.get_or_insert_with(String::new).push(char),
        }
    }
    arguments.extend(current);

    Ok(arguments)
}

/// The arguments of a command the Commands page may run: they start with a command's name.
pub fn checked_arguments(line: &str) -> Result<Vec<String>, LineError> {
    let arguments = arguments(line)?;
    let name = arguments.first().ok_or(LineError::NoCommand)?;
    if !is_command_name(name) {
        return Err(LineError::NoCommand);
    }
    if REFUSED.contains(&name.as_str()) {
        return Err(LineError::Refused(name.clone()));
    }

    Ok(arguments)
}

/// A command's name, such as `migrate` or `queue:retry-batch`. The server script checks the same.
pub fn is_command_name(name: &str) -> bool {
    let mut parts = name.split(':');
    let first = parts.next().unwrap_or_default();
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-')
    };

    first.starts_with(|char: char| char.is_ascii_lowercase()) && is_part(first) && parts.all(is_part)
}

/// The arguments written back as one line, quoting the ones a shell would split or change.
pub fn line(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| {
            let plain = !argument.is_empty()
                && !argument
                    .chars()
                    .any(|char| char.is_whitespace() || matches!(char, '\'' | '"' | '\\'));
            if plain {
                argument.clone()
            } else {
                format!("'{}'", argument.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, PartialEq, Serialize)]
pub struct CommandGroup {
    /// The part of the commands' names before the colon, or empty for the ones without one.
    pub namespace: String,
    pub commands: Vec<AvailableCommand>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct AvailableCommand {
    pub name: String,
    pub description: String,
}

/// The commands in the help a Site's `list` prints, grouped as it groups them.
pub fn available(help: &str) -> Vec<CommandGroup> {
    let mut groups: Vec<CommandGroup> = Vec::new();
    let mut in_commands = false;

    for line in help.lines() {
        if line.trim_end() == "Commands:" {
            in_commands = true;
            groups.push(CommandGroup {
                namespace: String::new(),
                commands: Vec::new(),
            });
            continue;
        }
        if !in_commands || line.trim().is_empty() {
            continue;
        }

        if let Some(rest) = line.strip_prefix("  ") {
            let (name, description) = rest.trim().split_once(char::is_whitespace).unwrap_or((rest.trim(), ""));
            if is_command_name(name)
                && let Some(group) = groups.last_mut()
            {
                group.commands.push(AvailableCommand {
                    name: name.to_owned(),
                    description: description.trim().to_owned(),
                });
            }
        } else if let Some(namespace) = line.strip_prefix(' ') {
            groups.push(CommandGroup {
                namespace: namespace.trim().to_owned(),
                commands: Vec::new(),
            });
        } else {
            in_commands = false;
        }
    }

    groups.retain(|group| !group.commands.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_line_like_a_shell() {
        assert_eq!(
            arguments(r#"users:create 'Ada Lovelace' "ada@example.com" --admin a\ b "say \"hi\"""#).unwrap(),
            [
                "users:create",
                "Ada Lovelace",
                "ada@example.com",
                "--admin",
                "a b",
                r#"say "hi""#
            ]
        );
        assert_eq!(arguments("  migrate   --force ").unwrap(), ["migrate", "--force"]);
        assert_eq!(arguments("x ''").unwrap(), ["x", ""]);
        assert_eq!(arguments("x 'open"), Err(LineError::UnclosedQuote));
    }

    #[test]
    fn needs_a_command_name_first() {
        assert_eq!(checked_arguments("--force"), Err(LineError::NoCommand));
        assert_eq!(checked_arguments(""), Err(LineError::NoCommand));
        assert_eq!(checked_arguments("Migrate"), Err(LineError::NoCommand));
        assert_eq!(checked_arguments("serve"), Err(LineError::Refused("serve".to_owned())));
        assert!(checked_arguments("queue:retry-batch 3").is_ok());
        assert!(!is_command_name("cache:"));
        assert!(!is_command_name("a;b"));
    }

    #[test]
    fn writes_arguments_back_as_a_line_that_splits_the_same() {
        let original = vec![
            "users:create".to_owned(),
            "Ada L".to_owned(),
            "it's".to_owned(),
            String::new(),
        ];

        let written = line(&original);

        assert_eq!(written, r#"users:create 'Ada L' 'it'\''s' ''"#);
        assert_eq!(arguments(&written).unwrap(), original);
    }

    #[test]
    fn reads_the_list_of_commands() {
        let help = "Laravel for Rust 0.3.0\n\nUsage: app [OPTIONS] <COMMAND>\n\nOptions:\n  -q, --quiet  Show errors only\n\nCommands:\n  help          Display help for a command\n  migrate       Run the pending migrations\n\n cache\n  cache:clear   Clear the application cache\n\n posts\n  posts:publish Publish a post\n";

        let groups = available(help);

        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].namespace, "");
        assert_eq!(groups[0].commands[1].name, "migrate");
        assert_eq!(groups[0].commands[1].description, "Run the pending migrations");
        assert_eq!(groups[2].namespace, "posts");
        assert_eq!(groups[2].commands[0].name, "posts:publish");
    }
}
