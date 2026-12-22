//! Splits a typed command line into arguments, and reads a Site's `list` output, for the Commands page.

use serde::Serialize;

use crate::models::SiteKind;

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
    #[error("Replace {0} with a value.")]
    Placeholder(String),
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
pub fn checked_arguments(line: &str, kind: SiteKind) -> Result<Vec<String>, LineError> {
    let arguments = arguments(line)?;
    let name = arguments.first().ok_or(LineError::NoCommand)?;
    if !is_command_name_for(name, kind) {
        return Err(LineError::NoCommand);
    }
    if REFUSED.contains(&name.as_str()) {
        return Err(LineError::Refused(name.clone()));
    }
    if let Some(placeholder) = arguments.iter().find(|argument| is_placeholder(argument)) {
        return Err(LineError::Placeholder(placeholder.clone()));
    }

    Ok(arguments)
}

/// A required argument's placeholder the Commands page puts in, such as `<NAME>`, still to be replaced.
fn is_placeholder(argument: &str) -> bool {
    argument
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .is_some_and(|name| !name.is_empty() && !name.contains(['<', '>']))
}

/// Whether a Site of this kind can have a command by this name. The server script checks the same.
pub fn is_command_name_for(name: &str, kind: SiteKind) -> bool {
    match kind {
        SiteKind::Rust => is_command_name(name),
        // Laravel PHP allows capitals, and a digit first.
        SiteKind::Php => {
            name.split(':').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            }) && name.starts_with(|char: char| char.is_ascii_alphanumeric())
        }
    }
}

/// A Rust Site's command's name, such as `migrate` or `queue:retry-batch`.
fn is_command_name(name: &str) -> bool {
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

/// What the Commands page shows in place of a secret.
pub const HIDDEN: &str = "********";

/// Words in an option's name that mean its value is a secret, such as `--password` or `--api-token`.
const SECRET_WORDS: [&str; 7] = [
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api-key",
    "credential",
];

/// Whether an option, such as `--password` or `--db-password`, takes a secret.
fn is_secret_option(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace('_', "-");
    SECRET_WORDS.iter().any(|word| name.contains(word))
}

/// The arguments with the values of secret options, such as `--password=…` or `--password …`,
/// replaced by [`HIDDEN`], and the values that were hidden.
pub fn redacted(arguments: &[String]) -> (Vec<String>, Vec<String>) {
    let mut shown = Vec::with_capacity(arguments.len());
    let mut secrets = Vec::new();
    let mut next_is_secret = false;
    for argument in arguments {
        if std::mem::take(&mut next_is_secret) && !argument.starts_with('-') {
            secrets.push(argument.clone());
            shown.push(HIDDEN.to_owned());
            continue;
        }
        match argument.strip_prefix("--").map(|option| option.split_once('=')) {
            Some(Some((name, value))) if is_secret_option(name) => {
                if !value.is_empty() {
                    secrets.push(value.to_owned());
                }
                shown.push(format!("--{name}={HIDDEN}"));
            }
            Some(None) if is_secret_option(&argument[2..]) => {
                next_is_secret = true;
                shown.push(argument.clone());
            }
            _ => shown.push(argument.clone()),
        }
    }

    (shown, secrets)
}

/// The output with every secret in it replaced by [`HIDDEN`], in case a command prints one back.
pub fn hide_secrets(output: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .filter(|secret| secret.len() >= 4)
        .fold(output.to_owned(), |output, secret| {
            output.replace(secret.as_str(), HIDDEN)
        })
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

/// A line at least this long may have been wrapped onto the next one.
const WRAPPED_LINE: usize = 60;

/// The commands in the help a Site's `list` prints, grouped as it groups them.
pub fn available(help: &str) -> Vec<CommandGroup> {
    let mut groups: Vec<CommandGroup> = Vec::new();
    let mut in_commands = false;
    // How long the line before was: help wraps at 100 columns, so a long one may go on below.
    let mut previous_length = 0;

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
            let rest = rest.trim_end();
            // A name is padded to the descriptions' column, so two spaces or the line's end follow
            // it. A long description wraps onto the next line at the same indent, with single spaces.
            let padded = rest.split_once("  ");
            let wraps_on = previous_length >= WRAPPED_LINE && padded.is_none();
            let (name, description) = padded
                .or_else(|| rest.split_once(' '))
                .map_or((rest, ""), |(name, description)| (name, description.trim()));
            if wraps_on {
                if let Some(command) = groups.last_mut().and_then(|group| group.commands.last_mut()) {
                    command.description.push(' ');
                    command.description.push_str(rest);
                }
            } else if is_command_name(name)
                && let Some(group) = groups.last_mut()
            {
                group.commands.push(AvailableCommand {
                    name: name.to_owned(),
                    description: description.to_owned(),
                });
            }
            previous_length = line.trim_end().len();
            continue;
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

/// What a Site's `help COMMAND` says about one command: how to call it, its arguments and every option.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct CommandHelp {
    /// The usage line without the binary's name, such as `migrate [OPTIONS] <NAME>`.
    pub usage: String,
    pub arguments: Vec<HelpArgument>,
    pub options: Vec<HelpOption>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct HelpArgument {
    /// The argument's name as help shows it, such as `<NAME>` or `[EMAIL]`.
    pub name: String,
    pub required: bool,
    pub description: String,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct HelpOption {
    /// What goes in the command line, such as `--force`: the long form when there is one.
    pub flag: String,
    /// The short form, such as `-f`, when there is one.
    pub short: Option<String>,
    /// The name of the value it takes, such as `STEP`, or `None` for a switch.
    pub value: Option<String>,
    /// Whether it can be given more than once, such as `-v -v`.
    pub repeatable: bool,
    pub description: String,
    pub default: Option<String>,
    pub possible_values: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Other,
    Arguments,
    Options,
}

/// Reads the long help a Site's `help COMMAND` prints, or `None` when it isn't help.
pub fn command_help(text: &str) -> Option<CommandHelp> {
    let mut help = CommandHelp::default();
    let mut section = Section::Other;
    let mut found_usage = false;
    // The lines under the entry being read, and whether they are a "Possible values:" list.
    let mut details: Vec<String> = Vec::new();
    let mut in_value_list = false;

    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();

        if indent == 0 && !trimmed.is_empty() {
            finish_entry(&mut help, section, &mut details);
            in_value_list = false;
            if let Some(usage) = trimmed.strip_prefix("Usage: ") {
                found_usage = true;
                help.usage = usage.split_once(' ').map_or(usage, |(_, rest)| rest).to_owned();
            }
            section = match trimmed {
                "Arguments:" => Section::Arguments,
                "Options:" => Section::Options,
                _ => Section::Other,
            };
            continue;
        }
        if section == Section::Other || trimmed.is_empty() {
            continue;
        }

        if indent < 6 || (section == Section::Options && trimmed.starts_with("--") && indent < 10) {
            // A new entry: "  -f, --force", "      --step <STEP>" or "  <NAME>", maybe with its
            // description on the same line after two spaces.
            finish_entry(&mut help, section, &mut details);
            in_value_list = false;
            let (spec, description) = trimmed.split_once("  ").unwrap_or((trimmed, ""));
            details.push(spec.trim().to_owned());
            details.push(description.trim().to_owned());
        } else if !details.is_empty() {
            if trimmed == "Possible values:" {
                in_value_list = true;
            } else if in_value_list && let Some(value) = trimmed.strip_prefix("- ") {
                let name = value.split_once(':').map_or(value, |(name, _)| name);
                details.push(format!("[possible value: {}]", name.trim()));
            } else {
                in_value_list = false;
                details.push(trimmed.to_owned());
            }
        }
    }
    finish_entry(&mut help, section, &mut details);

    found_usage.then_some(help)
}

/// Turns the lines of one argument or option, its spec first, into an entry of `help`.
fn finish_entry(help: &mut CommandHelp, section: Section, details: &mut Vec<String>) {
    if details.is_empty() {
        return;
    }
    let lines = std::mem::take(details);
    let spec = &lines[0];

    let mut description = Vec::new();
    let mut default = None;
    let mut possible_values = Vec::new();
    for line in &lines[1..] {
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            for note in line[1..line.len() - 1].split("] [") {
                if let Some(value) = note.strip_prefix("default: ") {
                    default = Some(value.to_owned());
                } else if let Some(values) = note.strip_prefix("possible values: ") {
                    possible_values.extend(values.split(", ").map(str::to_owned));
                } else if let Some(value) = note.strip_prefix("possible value: ") {
                    possible_values.push(value.to_owned());
                }
            }
        } else {
            description.push(line.as_str());
        }
    }
    let description = description.join(" ");

    match section {
        Section::Arguments => {
            let name = spec.trim_end_matches("...").to_owned();
            if name.starts_with('<') || name.starts_with('[') {
                help.arguments.push(HelpArgument {
                    required: name.starts_with('<'),
                    name,
                    description,
                });
            }
        }
        Section::Options => {
            let repeatable = spec.ends_with("...");
            let spec = spec.trim_end_matches("...");
            let (flags, value) = match spec.find(['<', '[', '=']) {
                Some(start) => (&spec[..start], Some(&spec[start..])),
                None => (spec, None),
            };
            let value = value
                .map(|value| value.trim_matches(|char: char| matches!(char, ' ' | '=' | '<' | '>' | '[' | ']')))
                .filter(|value| !value.is_empty())
                .map(str::to_owned);

            let mut long = None;
            let mut short = None;
            for flag in flags.split(',').map(str::trim) {
                if flag.starts_with("--") {
                    long = Some(flag.to_owned());
                } else if flag.starts_with('-') {
                    short = Some(flag.to_owned());
                }
            }
            if let Some(flag) = long.clone().or_else(|| short.clone()) {
                help.options.push(HelpOption {
                    flag,
                    short: short.filter(|_| long.is_some()),
                    value,
                    repeatable,
                    description,
                    default,
                    possible_values,
                });
            }
        }
        Section::Other => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hides_the_values_of_secret_options() {
        let arguments: Vec<String> = [
            "admins:create",
            "Ada Lovelace",
            "--password=hunter22",
            "--api-token",
            "tok_123",
            "--DB_PASSWORD",
            "--force",
            "--name=ada",
        ]
        .map(String::from)
        .into();

        let (shown, secrets) = super::redacted(&arguments);

        assert_eq!(
            shown,
            [
                "admins:create",
                "Ada Lovelace",
                "--password=********",
                "--api-token",
                "********",
                "--DB_PASSWORD",
                "--force",
                "--name=ada",
            ]
        );
        assert_eq!(secrets, ["hunter22", "tok_123"]);
        assert_eq!(
            super::hide_secrets("Saved hunter22 for ada.", &secrets),
            "Saved ******** for ada."
        );
    }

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
        assert_eq!(checked_arguments("--force", SiteKind::Rust), Err(LineError::NoCommand));
        assert_eq!(checked_arguments("", SiteKind::Rust), Err(LineError::NoCommand));
        assert_eq!(checked_arguments("Migrate", SiteKind::Rust), Err(LineError::NoCommand));
        assert_eq!(
            checked_arguments("serve", SiteKind::Rust),
            Err(LineError::Refused("serve".to_owned()))
        );
        assert!(checked_arguments("queue:retry-batch 3", SiteKind::Rust).is_ok());
        assert_eq!(
            checked_arguments("users:create Ada <EMAIL>", SiteKind::Rust),
            Err(LineError::Placeholder("<EMAIL>".to_owned()))
        );
        assert!(checked_arguments("posts:publish '<b>Hi</b>'", SiteKind::Rust).is_ok());
        assert!(!is_command_name("cache:"));
        assert!(!is_command_name("a;b"));
    }

    #[test]
    fn a_php_sites_command_may_have_capitals() {
        assert!(checked_arguments("reports:sendAll --now", SiteKind::Php).is_ok());
        assert!(checked_arguments("2fa:reset", SiteKind::Php).is_ok());
        for line in ["--version", "", "cache:", "-x", "a;b", "a/b"] {
            assert_eq!(
                checked_arguments(line, SiteKind::Php),
                Err(LineError::NoCommand),
                "{line}"
            );
        }
        assert_eq!(
            checked_arguments("serve", SiteKind::Php),
            Err(LineError::Refused("serve".to_owned()))
        );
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
    fn reads_every_argument_and_option_of_a_command() {
        let text = "Run the pending migrations.\n\nUsage: app migrate [OPTIONS] <NAME> [EMAIL]\n\nArguments:\n  <NAME>\n          The user's name\n\n  [EMAIL]\n          Optional email to send to\n\nOptions:\n  -f, --force\n          Force the operation to run when in production, even though this is a long description that\n          should wrap past the width\n\n      --step <STEP>\n          The number of migrations to roll back\n          \n          [default: 1]\n\n      --format <FORMAT>\n          Pick a format\n          \n          [possible values: json, table]\n\n      --mode <MODE>\n          Pick a mode\n\n          Possible values:\n          - fast: Skip the checks\n          - safe: Check everything\n\n  -v, --verbose...\n          Increase output detail (-v, -vv, -vvv)\n\n  -h, --help\n          Print help (see a summary with '-h')\n";

        let help = command_help(text).unwrap();

        assert_eq!(help.usage, "migrate [OPTIONS] <NAME> [EMAIL]");
        assert_eq!(help.arguments.len(), 2);
        assert!(help.arguments[0].required);
        assert_eq!(help.arguments[1].name, "[EMAIL]");
        assert!(!help.arguments[1].required);
        let flags: Vec<_> = help.options.iter().map(|option| option.flag.as_str()).collect();
        assert_eq!(
            flags,
            ["--force", "--step", "--format", "--mode", "--verbose", "--help"]
        );
        assert_eq!(help.options[0].short.as_deref(), Some("-f"));
        assert_eq!(help.options[0].value, None);
        assert_eq!(
            help.options[0].description,
            "Force the operation to run when in production, even though this is a long description that should wrap past the width"
        );
        assert_eq!(help.options[1].value.as_deref(), Some("STEP"));
        assert_eq!(help.options[1].default.as_deref(), Some("1"));
        assert_eq!(help.options[1].description, "The number of migrations to roll back");
        assert_eq!(help.options[2].possible_values, ["json", "table"]);
        assert_eq!(help.options[3].possible_values, ["fast", "safe"]);
        assert_eq!(help.options[3].description, "Pick a mode");
        assert!(help.options[4].repeatable);
    }

    #[test]
    fn reads_help_with_descriptions_on_the_same_line() {
        let text = "Usage: app cache:clear [OPTIONS]\n\nOptions:\n      --store <STORE>  The store to clear\n  -q, --quiet          Show errors only\n";

        let help = command_help(text).unwrap();

        assert!(help.arguments.is_empty());
        assert_eq!(help.options[0].flag, "--store");
        assert_eq!(help.options[0].value.as_deref(), Some("STORE"));
        assert_eq!(help.options[0].description, "The store to clear");
        assert_eq!(help.options[1].short.as_deref(), Some("-q"));
        assert_eq!(command_help("error: unknown command `nope`"), None);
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

    #[test]
    fn joins_a_description_that_wrapped_onto_the_next_line() {
        let help = "Commands:\n\n admins\n  admins:create         Create an admin who signs in to the admin site. Without --password, a random\n  one is printed.\n  admins:delete         Delete an admin, and every session they have open in any browser right\n  now\n  admins:list           List the admins\n";

        let groups = available(help);

        let names: Vec<_> = groups[0].commands.iter().map(|command| command.name.as_str()).collect();
        assert_eq!(names, ["admins:create", "admins:delete", "admins:list"]);
        assert_eq!(
            groups[0].commands[0].description,
            "Create an admin who signs in to the admin site. Without --password, a random one is printed."
        );
        assert_eq!(
            groups[0].commands[1].description,
            "Delete an admin, and every session they have open in any browser right now"
        );
    }
}
