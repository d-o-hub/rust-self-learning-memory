//! RFC 4180 CSV field encoding shared by the CLI's CSV exports.
//!
//! Exports used to concatenate values with `,` and `\n`, so a field holding a
//! delimiter, a double quote or a line break added columns or split the record
//! (issue #1443). Every CSV-producing call site must encode through
//! [`write_record`] so the quoting rule lives in exactly one place.

use std::borrow::Cow;

/// Quote a single CSV field where RFC 4180 requires it.
///
/// A field is wrapped in double quotes when it contains the delimiter (`,`),
/// a double quote or a line break (`\n` / `\r`); embedded double quotes are
/// doubled. Everything else is returned unchanged, so rows that were already
/// well formed keep their exact bytes.
///
/// Leading and trailing spaces are deliberately *not* a quoting trigger: this
/// repository's CSV input path trims fields before reading them
/// (`commands/pattern/core/batch.rs` splits ids on `,` and trims each part), so
/// surrounding whitespace carries no meaning here and quoting it would churn
/// exports for no gain.
///
/// # Examples
///
/// ```
/// use do_memory_cli::csv::escape_field;
///
/// assert_eq!(escape_field("plain"), "plain");
/// assert_eq!(escape_field("a,b"), "\"a,b\"");
/// assert_eq!(escape_field("say \"hi\""), "\"say \"\"hi\"\"\"");
/// assert_eq!(escape_field("two\nlines"), "\"two\nlines\"");
/// ```
#[must_use]
pub fn escape_field(field: &str) -> Cow<'_, str> {
    let needs_quotes = field.contains([',', '"', '\n', '\r']);
    if !needs_quotes {
        return Cow::Borrowed(field);
    }

    let mut quoted = String::with_capacity(field.len() + 2);
    quoted.push('"');
    for ch in field.chars() {
        if ch == '"' {
            quoted.push('"');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    Cow::Owned(quoted)
}

/// Append one CSV record — every field, the `,` separators and the record
/// terminator — to `out`.
///
/// The terminator stays a single `\n` instead of RFC 4180's `\r\n` so the bytes
/// of rows that were already well formed do not change; both are accepted by
/// conforming readers.
///
/// # Examples
///
/// ```
/// use do_memory_cli::csv::write_record;
///
/// let mut out = String::new();
/// write_record(&mut out, &["id", "note, with comma"]);
/// assert_eq!(out, "id,\"note, with comma\"\n");
/// ```
pub fn write_record(out: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&escape_field(field));
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::{escape_field, write_record};

    #[test]
    fn plain_field_is_returned_unquoted() {
        let escaped = escape_field("deploy the staging cluster");

        assert_eq!(escaped, "deploy the staging cluster");
        assert!(
            matches!(escaped, std::borrow::Cow::Borrowed(_)),
            "an unquoted field must not allocate a new string"
        );
    }

    #[test]
    fn field_with_comma_is_quoted() {
        assert_eq!(escape_field("one,two"), "\"one,two\"");
    }

    #[test]
    fn field_with_double_quote_doubles_it() {
        assert_eq!(escape_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }

    #[test]
    fn field_with_newline_is_quoted() {
        assert_eq!(escape_field("first\nsecond"), "\"first\nsecond\"");
    }

    #[test]
    fn field_with_carriage_return_is_quoted() {
        assert_eq!(escape_field("first\rsecond"), "\"first\rsecond\"");
    }

    #[test]
    fn empty_field_stays_empty() {
        assert_eq!(escape_field(""), "");
    }

    #[test]
    fn surrounding_spaces_are_preserved_without_quoting() {
        assert_eq!(escape_field("  padded  "), "  padded  ");
    }

    #[test]
    fn record_joins_fields_and_terminates_with_newline() {
        let mut out = String::new();

        write_record(&mut out, &["a", "b,c", "say \"d\"", "e\nf"]);

        assert_eq!(out, "a,\"b,c\",\"say \"\"d\"\"\",\"e\nf\"\n");
    }

    #[test]
    fn header_only_record_is_one_line() {
        let mut out = String::new();

        write_record(
            &mut out,
            &["episode_id", "task_description", "steps", "outcome"],
        );

        assert_eq!(out, "episode_id,task_description,steps,outcome\n");
    }
}
