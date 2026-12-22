//! The SQL the Data page runs on a Site's database, through `cwh3-site-database NAME query`.

use serde::Serialize;

/// The most rows the page is sent. The script also cuts its output off at [`MAX_OUTPUT_BYTES`].
pub const MAX_ROWS: usize = 1000;

/// Where `cwh3-site-database NAME query` cuts its output off. Keep it alike with the script.
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// Postgres's SQLSTATE for a change refused inside a read-only transaction.
const READ_ONLY_REFUSED: &str = "25006";

/// One SQL statement, ready to send to the script.
#[derive(Debug, PartialEq)]
pub struct Statement {
    /// The statement without the comments around it or the semicolon after it.
    pub sql: String,
    /// Whether it returns rows (a SELECT, or a change with RETURNING), so the script prints them as CSV.
    pub returns_rows: bool,
    /// Whether it drops or empties something: DROP, TRUNCATE, or DELETE or UPDATE without a WHERE.
    pub is_drastic: bool,
}

/// What running a statement came to, as the page shows it.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Rows {
        columns: Vec<String>,
        /// `None` is NULL.
        rows: Vec<Vec<Option<String>>>,
        /// More rows came back than are shown.
        truncated: bool,
    },
    Done {
        /// What psql showed for it, like `UPDATE 3` or a query plan.
        message: String,
    },
    Failed {
        message: String,
        /// Postgres refused it because it changes data, which a read doesn't allow.
        changes_data: bool,
    },
}

/// Reads `sql` as one statement. Says why not when it is empty or holds more than one.
pub fn statement(sql: &str) -> Result<Statement, &'static str> {
    let tokens = tokens(sql);
    let mut statement_end = tokens.len();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind == Kind::Semicolon && token.depth == 0 {
            statement_end = index;
            if tokens[index + 1..].iter().any(|token| token.kind != Kind::Semicolon) {
                return Err("Run one statement at a time.");
            }
            break;
        }
    }
    let tokens = &tokens[..statement_end];
    let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
        return Err("Write a SQL statement to run.");
    };

    let words: Vec<(&str, usize)> = tokens
        .iter()
        .filter(|token| token.kind == Kind::Word)
        .map(|token| (token.text, token.depth))
        .collect();
    let at_top = |word: &str| {
        words
            .iter()
            .any(|(text, depth)| *depth == 0 && text.eq_ignore_ascii_case(word))
    };
    let first_word = words
        .first()
        .map(|(text, _)| text.to_ascii_lowercase())
        .unwrap_or_default();
    // The verb after any WITH, like the DELETE in WITH old AS (...) DELETE FROM ...
    let verb = words
        .iter()
        .filter(|(_, depth)| *depth == 0)
        .map(|(text, _)| text.to_ascii_lowercase())
        .find(|text| ["select", "insert", "update", "delete", "merge", "values", "table"].contains(&text.as_str()))
        .unwrap_or_default();

    let returns_rows = match first_word.as_str() {
        "select" | "values" | "table" => true,
        "with" => matches!(verb.as_str(), "select" | "values" | "table") || at_top("returning"),
        _ => at_top("returning"),
    };
    let is_drastic = words
        .iter()
        .any(|(text, _)| text.eq_ignore_ascii_case("drop") || text.eq_ignore_ascii_case("truncate"))
        || (matches!(verb.as_str(), "delete" | "update") && !at_top("where"));

    Ok(Statement {
        sql: sql[first.start..last.end].to_owned(),
        returns_rows,
        is_drastic,
    })
}

/// Words that can't be a plain table, alias or column name in a SELECT. Some, like `user`, read
/// like a column but return something else.
const NOT_A_NAME: &[&str] = &[
    "all",
    "as",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "distinct",
    "except",
    "false",
    "fetch",
    "for",
    "from",
    "full",
    "group",
    "having",
    "inner",
    "intersect",
    "into",
    "join",
    "lateral",
    "left",
    "limit",
    "localtime",
    "localtimestamp",
    "natural",
    "null",
    "offset",
    "on",
    "only",
    "order",
    "right",
    "select",
    "session_user",
    "tablesample",
    "true",
    "union",
    "user",
    "using",
    "where",
    "window",
];

/// What may follow the table in a SELECT whose rows can be edited.
const AFTER_THE_TABLE: &[&str] = &[
    "where", "order", "limit", "offset", "fetch", "group", "having", "window", "for",
];

/// The table a SELECT reads its rows from, named as the Data page names tables, when every column
/// it returns is one of that table's own columns: `*` or plain column names from one table, with
/// no join, expression, alias for a column, set operation or WITH. The page then lets those rows
/// be edited. `None` whenever that isn't certain.
pub fn source_table(sql: &str) -> Option<String> {
    let statement = statement(sql).ok()?;
    let tokens = tokens(&statement.sql);
    let keyword = |token: &Token, word: &str| {
        token.depth == 0 && token.kind == Kind::Word && token.text.eq_ignore_ascii_case(word)
    };
    if tokens.iter().any(|token| {
        ["union", "intersect", "except", "join", "into", "lateral", "tablesample"]
            .iter()
            .any(|word| keyword(token, word))
    }) {
        return None;
    }

    let (first, rest) = tokens.split_first()?;
    if !keyword(first, "select") {
        return None;
    }
    let from = rest.iter().position(|token| keyword(token, "from"))?;
    let (items, after) = (&rest[..from], &rest[from + 1..]);

    let (mut table_name, after) = dotted_name(after)?;
    let (alias, after) = match after {
        [as_word, alias, after @ ..] if keyword(as_word, "as") => (Some(name(alias)?), after),
        [alias, after @ ..] if name(alias).is_some() => (name(alias), after),
        _ => (None, after),
    };
    if let Some(next) = after.first()
        && !AFTER_THE_TABLE.iter().any(|word| keyword(next, word))
    {
        return None;
    }
    let table = table_name.pop()?;
    let table_name = match table_name.as_slice() {
        [] => table.clone(),
        [schema] if schema == "public" => table.clone(),
        [schema] => format!("{schema}.{table}"),
        _ => return None,
    };
    let qualifier = alias.unwrap_or(table);

    if items.is_empty() {
        return None;
    }
    for item in items.split(|token| token.depth == 0 && token.text == ",") {
        let plain = match item {
            [star] => star.text == "*" || name(star).is_some(),
            [owner, dot, column] => {
                name(owner).is_some_and(|owner| owner == qualifier)
                    && dot.text == "."
                    && (column.text == "*" || name(column).is_some())
            }
            _ => false,
        };
        if !plain {
            return None;
        }
    }

    Some(table_name)
}

/// A name of one or more parts, like `posts` or `public.posts`, and the tokens after it.
fn dotted_name<'a, 'b>(tokens: &'a [Token<'b>]) -> Option<(Vec<String>, &'a [Token<'b>])> {
    let (first, mut rest) = tokens.split_first()?;
    let mut parts = vec![name(first)?];
    while let [dot, part, after @ ..] = rest
        && dot.text == "."
    {
        parts.push(name(part)?);
        rest = after;
    }

    Some((parts, rest))
}

/// What a plain or "quoted" identifier names, as Postgres reads it.
fn name(token: &Token) -> Option<String> {
    match token.kind {
        Kind::Word => {
            let name = token.text.to_ascii_lowercase();
            (!NOT_A_NAME.contains(&name.as_str())).then_some(name)
        }
        _ if token.text.len() > 2 && token.text.starts_with('"') && token.text.ends_with('"') => {
            Some(token.text[1..token.text.len() - 1].replace("\"\"", "\""))
        }
        _ => None,
    }
}

/// The rows from the script's CSV: a header of column names, then every value quoted and NULL
/// left empty. A last row the script cut off is left out.
pub fn rows(output: &str) -> Outcome {
    let (mut records, complete) = records(output);
    let columns = if records.is_empty() {
        Vec::new()
    } else {
        records.remove(0).into_iter().map(Option::unwrap_or_default).collect()
    };
    let truncated = !complete || records.len() > MAX_ROWS || output.len() >= MAX_OUTPUT_BYTES;
    records.truncate(MAX_ROWS);

    Outcome::Rows {
        columns,
        rows: records,
        truncated,
    }
}

/// Postgres's error from the script's error output, without the lines that point into the SQL the
/// script wrapped it in. Anything else the script says is passed on as it is.
pub fn failure(error_output: &str) -> Outcome {
    let mut changes_data = false;
    let mut lines = Vec::new();
    for line in error_output.lines() {
        if let Some(rest) = line.strip_prefix("ERROR:") {
            let rest = rest.trim();
            let message = match rest.split_once(": ") {
                Some((code, message)) if is_sqlstate(code) => {
                    changes_data |= code == READ_ONLY_REFUSED;
                    message
                }
                _ => rest,
            };
            lines.push(format!("ERROR: {message}"));
        } else if line.starts_with("DETAIL:") || line.starts_with("HINT:") {
            lines.push(line.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    if lines.is_empty() {
        lines.extend(
            error_output
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && *line != "Broken pipe")
                .map(str::to_owned),
        );
    }

    Outcome::Failed {
        message: lines.join("\n"),
        changes_data,
    }
}

fn is_sqlstate(code: &str) -> bool {
    code.len() == 5
        && code
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
}

/// CSV records as COPY writes them: a quoted field is a value, an empty unquoted one is NULL, and
/// every record ends with a newline. False when the last one has none, because it was cut off.
fn records(output: &str) -> (Vec<Vec<Option<String>>>, bool) {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut in_quotes = false;
    let mut started = false;
    let mut chars = output.chars().peekable();
    while let Some(char) = chars.next() {
        started = true;
        if in_quotes {
            match char {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => in_quotes = false,
                _ => field.push(char),
            }
            continue;
        }
        match char {
            '"' => {
                quoted = true;
                in_quotes = true;
            }
            ',' | '\n' => {
                let value = std::mem::take(&mut field);
                record.push((quoted || !value.is_empty()).then_some(value));
                quoted = false;
                if char == '\n' {
                    records.push(std::mem::take(&mut record));
                    started = false;
                }
            }
            _ => field.push(char),
        }
    }

    (records, !started)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Semicolon,
    Other,
}

#[derive(Debug)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
    start: usize,
    end: usize,
    /// How many parentheses it is inside.
    depth: usize,
}

/// The statement's words, semicolons and everything else, skipping comments and whitespace.
/// Quoted text and identifiers are one token each, so nothing in them counts as a keyword.
fn tokens(sql: &str) -> Vec<Token<'_>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let byte = bytes[index];
        let kind = match byte {
            _ if byte.is_ascii_whitespace() => {
                index += 1;
                continue;
            }
            b'-' if bytes.get(index + 1) == Some(&b'-') => {
                index = sql[index..].find('\n').map_or(bytes.len(), |offset| index + offset + 1);
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = block_comment_end(bytes, index);
                continue;
            }
            b'\'' => {
                let escapes = tokens.last().is_some_and(|token: &Token| {
                    token.end == index && token.kind == Kind::Word && token.text.eq_ignore_ascii_case("e")
                });
                index = quoted_end(bytes, index, b'\'', escapes);
                Kind::Other
            }
            b'"' => {
                index = quoted_end(bytes, index, b'"', false);
                Kind::Other
            }
            b'$' if dollar_tag(sql, index).is_some() => {
                let tag = dollar_tag(sql, index).unwrap_or_default();
                index = sql[index + tag.len()..]
                    .find(tag)
                    .map_or(bytes.len(), |offset| index + tag.len() + offset + tag.len());
                Kind::Other
            }
            b';' => {
                index += 1;
                Kind::Semicolon
            }
            b'(' | b')' => {
                index += 1;
                if byte == b'(' {
                    depth += 1;
                }
                let token_depth = if byte == b'(' {
                    depth - 1
                } else {
                    depth.saturating_sub(1)
                };
                if byte == b')' {
                    depth = depth.saturating_sub(1);
                }
                tokens.push(Token {
                    kind: Kind::Other,
                    text: &sql[start..index],
                    start,
                    end: index,
                    depth: token_depth,
                });
                continue;
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80 => {
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric()
                        || bytes[index] == b'_'
                        || bytes[index] == b'$'
                        || bytes[index] >= 0x80)
                {
                    index += 1;
                }
                Kind::Word
            }
            _ => {
                index += 1;
                while index < bytes.len() && !sql.is_char_boundary(index) {
                    index += 1;
                }
                Kind::Other
            }
        };
        tokens.push(Token {
            kind,
            text: &sql[start..index],
            start,
            end: index,
            depth,
        });
    }

    tokens
}

/// Where a /* comment */ that starts at `start` ends. They nest in Postgres.
fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 0;
    let mut index = start;
    while index + 1 < bytes.len() {
        match (bytes[index], bytes[index + 1]) {
            (b'/', b'*') => {
                depth += 1;
                index += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return index;
                }
            }
            _ => index += 1,
        }
    }

    bytes.len()
}

/// Where the quoted text that starts at `start` ends. A doubled quote is part of it, and so is
/// a quote after a backslash in an E'' string.
fn quoted_end(bytes: &[u8], start: usize, quote: u8, escapes: bool) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        if escapes && bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            if bytes.get(index + 1) == Some(&quote) {
                index += 2;
                continue;
            }
            return index + 1;
        }
        index += 1;
    }

    bytes.len()
}

/// The $tag$ that opens dollar-quoted text at `start`, like `$$` or `$body$`. Not `$1`.
fn dollar_tag(sql: &str, start: usize) -> Option<&str> {
    let rest = &sql[start + 1..];
    let length = rest.find('$')?;
    let tag = &rest[..length];
    let is_tag = tag.is_empty()
        || (!tag.starts_with(|char: char| char.is_ascii_digit())
            && tag.chars().all(|char| char.is_alphanumeric() || char == '_'));

    is_tag.then(|| &sql[start..start + length + 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_loses_its_semicolon_and_the_comments_around_it() {
        let statement = statement("-- the newest\nSELECT * FROM posts -- all of them\n;\n  ").unwrap();

        assert_eq!(statement.sql, "SELECT * FROM posts");
        assert!(statement.returns_rows);
        assert!(!statement.is_drastic);
    }

    #[test]
    fn only_one_statement_runs_at_a_time() {
        assert_eq!(statement("SELECT 1; SELECT 2"), Err("Run one statement at a time."));
        assert_eq!(statement("  ;; -- nothing"), Err("Write a SQL statement to run."));
        assert_eq!(statement(""), Err("Write a SQL statement to run."));
        assert!(statement("SELECT 1;;").is_ok());
    }

    #[test]
    fn semicolons_in_quotes_comments_and_functions_dont_end_it() {
        for sql in [
            "SELECT ';'",
            "SELECT E'\\';'",
            "SELECT \"a;b\" FROM t",
            "SELECT 1 /* ; /* nested ; */ ; */",
            "CREATE FUNCTION f() RETURNS int AS $body$ SELECT 1; $body$ LANGUAGE sql",
            "SELECT $$;$$",
        ] {
            assert!(statement(sql).is_ok(), "{sql}");
        }
        assert!(statement("SELECT $1; SELECT 2").is_err());
    }

    #[test]
    fn it_knows_which_statements_return_rows() {
        let returns_rows = |sql: &str| statement(sql).unwrap().returns_rows;

        assert!(returns_rows("select 1"));
        assert!(returns_rows("VALUES (1)"));
        assert!(returns_rows("TABLE posts"));
        assert!(returns_rows("WITH recent AS (SELECT 1) SELECT * FROM recent"));
        assert!(returns_rows("UPDATE posts SET title = 'x' WHERE id = 1 RETURNING id"));
        assert!(returns_rows(
            "WITH gone AS (DELETE FROM posts WHERE id = 1 RETURNING *) SELECT * FROM gone"
        ));
        assert!(!returns_rows(
            "WITH old AS (SELECT 1) DELETE FROM posts WHERE id IN (SELECT * FROM old)"
        ));
        assert!(!returns_rows("UPDATE posts SET title = 'returning' WHERE id = 1"));
        assert!(!returns_rows("EXPLAIN SELECT 1"));
        assert!(!returns_rows("CREATE INDEX ON posts (title)"));
    }

    #[test]
    fn it_knows_which_statements_drop_or_empty_something() {
        let is_drastic = |sql: &str| statement(sql).unwrap().is_drastic;

        assert!(is_drastic("DROP TABLE posts"));
        assert!(is_drastic("truncate posts"));
        assert!(is_drastic("ALTER TABLE posts DROP COLUMN title"));
        assert!(is_drastic("DELETE FROM posts"));
        assert!(is_drastic(
            "UPDATE posts SET title = (SELECT title FROM drafts WHERE id = 1)"
        ));
        assert!(is_drastic("WITH old AS (SELECT 1) DELETE FROM posts"));
        assert!(!is_drastic("DELETE FROM posts WHERE id = 1"));
        assert!(!is_drastic("UPDATE posts SET title = 'x' WHERE id = 1"));
        assert!(!is_drastic("SELECT 'drop table posts'"));
        assert!(!is_drastic("SELECT * FROM posts -- truncate"));
        assert!(!is_drastic("INSERT INTO posts (title) VALUES ('x')"));
    }

    #[test]
    fn it_knows_the_table_a_plain_select_reads() {
        for (sql, table) in [
            ("SELECT * FROM posts", "posts"),
            (
                "select id, title from Posts where id > 3 order by title desc limit 10;",
                "posts",
            ),
            (
                "SELECT p.id, p.\"Title\" FROM public.posts AS p WHERE p.id = 1",
                "posts",
            ),
            ("SELECT posts.* FROM posts", "posts"),
            ("SELECT id FROM \"My \"\"table\"\"\"", "My \"table\""),
            ("SELECT id FROM audit.events ORDER BY id", "audit.events"),
            ("SELECT id FROM posts p", "posts"),
        ] {
            assert_eq!(source_table(sql).as_deref(), Some(table), "{sql}");
        }
    }

    #[test]
    fn it_doesnt_say_which_table_when_the_rows_could_come_from_elsewhere() {
        for sql in [
            "SELECT 1",
            "SELECT id, upper(title) FROM posts",
            "SELECT title AS id FROM posts",
            "SELECT id, title t FROM posts",
            "SELECT id, user FROM posts",
            "SELECT DISTINCT id FROM posts",
            "SELECT p.id FROM posts JOIN users u ON true",
            "SELECT id FROM posts, users",
            "SELECT id FROM posts UNION SELECT id FROM users",
            "WITH posts AS (SELECT 1 AS id) SELECT id FROM posts",
            "SELECT id FROM (SELECT 1 AS id) posts",
            "SELECT id FROM generate_series(1, 3) id",
            "SELECT x.id FROM posts",
            "SELECT p.id FROM posts AS p TABLESAMPLE SYSTEM (10)",
            "SELECT id FROM a.b.c",
            "UPDATE posts SET title = 'x' RETURNING id",
            "SELECT FROM posts",
            "SELECT id FROM posts; SELECT 2",
        ] {
            assert_eq!(source_table(sql), None, "{sql}");
        }
    }

    #[test]
    fn rows_keep_nulls_apart_from_empty_text() {
        let outcome = rows("id,title,body\n\"1\",\"Comma, \"\"quote\"\"\",\"line1\nline2\"\n\"2\",,\"\"\n");

        assert_eq!(
            outcome,
            Outcome::Rows {
                columns: vec!["id".into(), "title".into(), "body".into()],
                rows: vec![
                    vec![
                        Some("1".into()),
                        Some("Comma, \"quote\"".into()),
                        Some("line1\nline2".into())
                    ],
                    vec![Some("2".into()), None, Some(String::new())],
                ],
                truncated: false,
            }
        );
    }

    #[test]
    fn rows_cut_off_by_the_script_are_marked() {
        let Outcome::Rows { rows, truncated, .. } = rows("id\n\"1\"\n\"2") else {
            panic!("not rows");
        };
        assert_eq!(rows, vec![vec![Some("1".to_owned())]]);
        assert!(truncated);

        let many = format!("id\n{}", "\"1\"\n".repeat(MAX_ROWS + 1));
        let Outcome::Rows { rows, truncated, .. } = super::rows(&many) else {
            panic!("not rows");
        };
        assert_eq!(rows.len(), MAX_ROWS);
        assert!(truncated);

        assert_eq!(
            super::rows(""),
            Outcome::Rows {
                columns: vec![],
                rows: vec![],
                truncated: false
            }
        );
    }

    #[test]
    fn a_failure_reads_postgres_error_and_whether_it_changes_data() {
        let outcome = failure(
            "ERROR:  25006: cannot execute UPDATE in a read-only transaction\nLOCATION:  PreventCommandIfReadOnly, utility.c:414\n",
        );
        assert_eq!(
            outcome,
            Outcome::Failed {
                message: "ERROR: cannot execute UPDATE in a read-only transaction".into(),
                changes_data: true,
            }
        );

        let outcome = failure(
            "ERROR:  42P01: relation \"secrets\" does not exist\nLINE 1: COPY (SELECT * FROM secrets) TO STDOUT\n                            ^\nHINT:  Check the name.\nLOCATION:  parserOpenTable, parse_relation.c:1449\n",
        );
        assert_eq!(
            outcome,
            Outcome::Failed {
                message: "ERROR: relation \"secrets\" does not exist\nHINT: Check the name.".into(),
                changes_data: false,
            }
        );

        let outcome = failure("A Deployment of 'demo' is running. Try again once it has finished.\n");
        assert_eq!(
            outcome,
            Outcome::Failed {
                message: "A Deployment of 'demo' is running. Try again once it has finished.".into(),
                changes_data: false,
            }
        );
    }
}
