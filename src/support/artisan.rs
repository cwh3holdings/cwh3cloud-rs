//! Reads what a PHP Site's `artisan` says about its commands, for the Commands page: `list` and
//! `help COMMAND` with `--format=json`, and the names of the commands its own code defines
//! (`cwh3-site-command NAME --app-commands`).

use serde_json::Value;

use crate::support::site_commands::{AvailableCommand, CommandGroup, CommandHelp, HelpArgument, HelpOption};

/// The heading of the commands the Site's own code defines, which come before every other.
pub const OWN_COMMANDS: &str = "This app's own commands";

/// Options every artisan command has, which say nothing about the command itself.
const GLOBAL_OPTIONS: [&str; 9] = [
    "help",
    "silent",
    "quiet",
    "verbose",
    "version",
    "ansi",
    "no-ansi",
    "no-interaction",
    "env",
];

/// The commands `artisan list --format=json` printed: the app's `own` first, then the ones without
/// a namespace, then each namespace. Empty when the output isn't a list of commands.
pub fn available(output: &str, own: &[String]) -> Vec<CommandGroup> {
    let list = json(output).unwrap_or_default();
    let mut groups: Vec<CommandGroup> = [OWN_COMMANDS, ""]
        .map(|namespace| CommandGroup {
            namespace: namespace.to_owned(),
            commands: Vec::new(),
        })
        .into();

    for command in list["commands"].as_array().into_iter().flatten() {
        let Some(name) = command["name"].as_str() else {
            continue;
        };
        if command["hidden"] == true {
            continue;
        }
        let namespace = if own.iter().any(|own| own == name) {
            OWN_COMMANDS
        } else {
            name.split_once(':').map_or("", |(namespace, _)| namespace)
        };
        let command = AvailableCommand {
            name: name.to_owned(),
            description: text(&command["description"]),
        };
        match groups.iter_mut().find(|group| group.namespace == namespace) {
            Some(group) => group.commands.push(command),
            None => groups.push(CommandGroup {
                namespace: namespace.to_owned(),
                commands: vec![command],
            }),
        }
    }

    groups[2..].sort_by(|a, b| a.namespace.cmp(&b.namespace));
    groups.retain(|group| !group.commands.is_empty());
    groups
}

/// The names `cwh3-site-command NAME --app-commands` printed on its last line. Empty when it
/// didn't, which only leaves the app's commands among the others.
pub fn own_commands(output: &str) -> Vec<String> {
    output
        .trim_end()
        .lines()
        .last()
        .and_then(|line| serde_json::from_str(line).ok())
        .unwrap_or_default()
}

/// What `artisan help COMMAND --format=json` printed, or `None` when it isn't a command's help.
pub fn command_help(output: &str) -> Option<CommandHelp> {
    let command = json(output)?;
    command["name"].as_str()?;
    // PHP writes an empty list as [] and any other as an object, whose order is the command's.
    let entries = |kind: &str| -> Vec<(String, Value)> {
        command["definition"][kind]
            .as_object()
            .map(|entries| {
                entries
                    .iter()
                    .map(|(key, entry)| (key.clone(), entry.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };

    let arguments = entries("arguments")
        .into_iter()
        .map(|(key, argument)| {
            let required = argument["is_required"] == true;
            HelpArgument {
                name: if required {
                    format!("<{key}>")
                } else {
                    format!("[{key}]")
                },
                required,
                description: text(&argument["description"]),
            }
        })
        .collect();
    let options = entries("options")
        .into_iter()
        .filter(|(key, _)| !GLOBAL_OPTIONS.contains(&key.as_str()))
        .map(|(key, option)| HelpOption {
            flag: format!("--{key}"),
            short: Some(text(&option["shortcut"])).filter(|short| !short.is_empty()),
            value: (option["accept_value"] == true).then(|| key.to_uppercase()),
            repeatable: option["is_multiple"] == true,
            description: text(&option["description"]),
            default: match &option["default"] {
                Value::String(default) if !default.is_empty() => Some(default.clone()),
                Value::Number(default) => Some(default.to_string()),
                _ => None,
            },
            possible_values: Vec::new(),
        })
        .collect();

    Some(CommandHelp {
        usage: text(&command["usage"][0]),
        arguments,
        options,
    })
}

/// The JSON object artisan printed, on a line of its own: PHP may have written a warning before it.
fn json(output: &str) -> Option<Value> {
    output
        .lines()
        .filter(|line| line.starts_with('{'))
        .find_map(|line| serde_json::from_str(line).ok())
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"PHP Deprecated:  Something old in /home/demo/x.php on line 1
{"application":{"name":"Laravel Framework"},"commands":[{"name":"_complete","description":"","hidden":true},{"name":"migrate","description":"Run the database migrations","hidden":false},{"name":"users:invite","description":"Invite someone","hidden":false},{"name":"users:list","description":"From a package","hidden":false},{"name":"cache:clear","description":"Flush the cache","hidden":false},{"name":"tidy","description":"Tidy up","hidden":false}]}"#;

    #[test]
    fn the_apps_own_commands_come_first() {
        let own = own_commands("\n[\"users:invite\",\"tidy\"]\n");

        let groups = available(LIST, &own);

        let listed: Vec<(&str, Vec<&str>)> = groups
            .iter()
            .map(|group| {
                (
                    group.namespace.as_str(),
                    group.commands.iter().map(|command| command.name.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                (OWN_COMMANDS, vec!["users:invite", "tidy"]),
                ("", vec!["migrate"]),
                ("cache", vec!["cache:clear"]),
                ("users", vec!["users:list"]),
            ]
        );
        assert_eq!(groups[0].commands[0].description, "Invite someone");
    }

    #[test]
    fn output_that_isnt_a_list_has_no_commands() {
        assert!(available("Could not open input file: artisan", &[]).is_empty());
        assert!(own_commands("Killed").is_empty());
        assert_eq!(command_help("Command \"nope\" is not defined."), None);
    }

    #[test]
    fn reads_a_commands_arguments_and_options_in_their_order() {
        let help = command_help(
            r#"{"name":"users:invite","description":"Invite someone","usage":["users:invite [--admin] [--days [DAYS]] [--] <name> [<email>]"],"help":"","definition":{"arguments":{"name":{"name":"name","is_required":true,"is_array":false,"description":"Their name","default":null},"email":{"name":"email","is_required":false,"is_array":false,"description":"Their address","default":null}},"options":{"admin":{"name":"--admin","shortcut":"-a","accept_value":false,"is_value_required":false,"is_multiple":false,"description":"Make them an admin","default":false},"days":{"name":"--days","shortcut":"","accept_value":true,"is_value_required":false,"is_multiple":true,"description":"How long it lasts","default":"7"},"help":{"name":"--help","shortcut":"-h","accept_value":false,"description":"","default":false}}},"hidden":false}"#,
        )
        .unwrap();

        assert_eq!(
            help.usage,
            "users:invite [--admin] [--days [DAYS]] [--] <name> [<email>]"
        );
        assert_eq!(help.arguments[0].name, "<name>");
        assert!(help.arguments[0].required);
        assert_eq!(help.arguments[1].name, "[email]");
        assert_eq!(help.options.len(), 2);
        assert_eq!(help.options[0].flag, "--admin");
        assert_eq!(help.options[0].short.as_deref(), Some("-a"));
        assert_eq!(help.options[0].value, None);
        assert_eq!(help.options[0].default, None);
        assert_eq!(help.options[1].value.as_deref(), Some("DAYS"));
        assert_eq!(help.options[1].short, None);
        assert_eq!(help.options[1].default.as_deref(), Some("7"));
        assert!(help.options[1].repeatable);
    }

    #[test]
    fn a_command_without_arguments_has_none() {
        let help = command_help(
            r#"{"name":"down","description":"","usage":["down"],"definition":{"arguments":[],"options":[]}}"#,
        )
        .unwrap();

        assert!(help.arguments.is_empty());
        assert!(help.options.is_empty());
    }
}
