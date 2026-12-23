//! A block's data, derived from its query's result once.
//!
//! - `graph`: nodes and relationships drawn on a graph canvas;
//! - `table`: a grid drawn directly from the query's result;
//! - `card`: one headline value from the first row, with an optional note and tone;
//! - `text`, `steps`: words of the page's own;
//! - `findings`: an investigation report's, drawn from the run's `report`.

use khonsu_page::model::{Block, Note};
use serde::Serialize;

use crate::query::QueryResult;

/// Something the window says in its own language: a key of its string table with what fills the
/// key's `{}` placeholders, or words that are already words (an engine's error).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Words {
    Keyed { key: &'static str, args: Vec<String> },
    Plain { text: String },
}

impl Words {
    pub fn keyed(key: &'static str, args: &[&str]) -> Self {
        Self::Keyed { key, args: args.iter().map(|arg| arg.to_string()).collect() }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain { text: text.into() }
    }
}

/// A `graph`'s data-driven look: the node property that colors the nodes, fixed colors for some
/// of its values (each a name from `khonsu_page::model::GRAPH_COLORS` or `#rrggbb`), and the
/// numeric property that sizes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct NodeStyle {
    pub color: Option<String>,
    pub colors: Vec<(String, String)>,
    pub size: Option<String>,
}

/// Everything one block needs to render, or why it cannot.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedBlock {
    /// The block's id, unique on its page; the view keys on it.
    pub name: String,
    /// `title` when written, the block's name otherwise.
    pub title: String,
    pub kind: String,
    /// The query it draws; the view keys tables by it.
    pub query: String,
    /// A `card`'s value, ready to show.
    pub card: Option<String>,
    /// The line under a `card`'s value: the page's words, or its column's
    /// value from the card's row.
    pub note: Option<String>,
    /// A `card`'s tone, as the page names it.
    pub tone: Option<String>,
    /// A `text` panel's words under its title.
    pub text: Option<String>,
    /// Whether a `graph`'s query returned nodes or relationships to draw: they are its result's
    /// `graph`, which the window reads from there.
    pub has_graph: bool,
    /// Rows the graph was drawn from when the query returned more than the
    /// page keeps: the panel says the graph is cut, not whole.
    pub graph_rows_cut: Option<usize>,
    /// The node property a `graph` captions its nodes by, and the one it groups them by.
    pub caption: Option<String>,
    pub group: Option<String>,
    /// A `graph`'s `labels` and `highlight`, as the page names them.
    pub labels: Option<String>,
    pub highlight: Option<String>,
    /// A `graph`'s `color`, `colors` and `size`.
    pub style: NodeStyle,
    /// The findings a `findings` block shows, by ID; empty shows every one.
    pub only: Vec<String>,
    /// What a `steps` block lists.
    pub items: Vec<String>,
    /// Additional note shown beside the title or under a card.
    pub notice: Option<Words>,
    /// Why there is nothing to draw: the query failed, or a column the block
    /// names is not in the result.
    pub failure: Option<Words>,
}

/// Prepare one block from its query's result, which is `None` for one that runs none.
/// A block whose query failed carries the failure instead of data.
pub(crate) fn prepare<R: std::borrow::Borrow<QueryResult>>(
    block: &Block,
    result: Option<&Result<R, Words>>,
) -> PreparedBlock {
    let base = |failure: Option<Words>| PreparedBlock {
        name: block.name.clone(),
        title: block.title.clone().unwrap_or_else(|| block.name.clone()),
        kind: block.kind.clone(),
        query: block.query.clone(),
        card: None,
        note: None,
        tone: block.tone.clone(),
        text: None,
        has_graph: false,
        graph_rows_cut: None,
        caption: block.caption.clone(),
        group: block.group.clone(),
        labels: block.labels.clone(),
        highlight: block.highlight.clone(),
        style: if block.kind == "graph" {
            NodeStyle {
                color: block.color.clone(),
                colors: block.colors.clone(),
                size: block.size_by.clone(),
            }
        } else {
            Default::default()
        },
        only: block.only.clone(),
        items: block.items.clone(),
        notice: None,
        failure,
    };

    if matches!(block.kind.as_str(), "text" | "steps" | "findings") {
        return PreparedBlock {
            // Words without a title are the words alone, not the block's id.
            title: block.title.clone().unwrap_or_default(),
            text: block.text.clone(),
            ..base(None)
        };
    }

    let Some(result) = result else {
        return base(Some(Words::keyed("page.query_missing", &[&block.query])));
    };
    let result: &QueryResult = match result {
        Ok(result) => result.borrow(),
        Err(error) => return base(Some(error.clone())),
    };

    if block.kind == "table" {
        return base(None);
    }

    if block.kind == "graph" {
        return PreparedBlock {
            has_graph: result.graph.is_some(),
            graph_rows_cut: result.truncated.then_some(result.rows.len()),
            ..base(None)
        };
    }

    let column = |name: &str| {
        result
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    };

    let ix = match block.value.as_deref() {
        Some(name) => match column(name) {
            Some(ix) => ix,
            None => return base(Some(missing_column(name, result))),
        },
        None if result.columns.is_empty() => {
            return base(Some(missing_column("value", result)))
        }
        None => 0,
    };
    let note = match &block.note {
        Some(Note::Text(words)) => Some(words.clone()),
        Some(Note::Column(name)) => match column(name) {
            Some(ix) => result
                .rows
                .first()
                .and_then(|row| row.get(ix))
                .map(|cell| group_thousands(cell)),
            None => return base(Some(missing_column(name, result))),
        },
        None => None,
    };
    // A year is a date, not a quantity: 2024, not 2,024.
    let format = |cell: &str| {
        if is_year_column(&result.columns[ix].name) {
            cell.to_string()
        } else {
            group_thousands(cell)
        }
    };
    let (value, notice) = match result.rows.first() {
        Some(row) => (
            format(row.get(ix).map(String::as_str).unwrap_or("")),
            (result.rows.len() > 1)
                .then(|| Words::keyed("page.card.first_row", &[&result.rows.len().to_string()])),
        ),
        None => (
            "—".to_string(),
            Some(Words::keyed("page.card.no_rows", &[])),
        ),
    };
    PreparedBlock {
        card: Some(value),
        note,
        notice,
        ..base(None)
    }
}

/// Whether a column holds years by its name: `year`, `fiscal_year`,
/// `year_built`, `yr`.
fn is_year_column(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "year" || word == "yr")
}

/// Plain numbers grouped by thousands (`1859708` -> `1,859,708`) with long
/// floats rounded; dates, words, and exponents pass through untouched.
fn group_thousands(cell: &str) -> String {
    let (sign, unsigned) = match cell.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", cell),
    };
    let (int, frac) = match unsigned.split_once('.') {
        Some((int, frac)) => (int, Some(frac)),
        None => (unsigned, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(int) || frac.is_some_and(|f| !digits(f)) {
        return cell.to_string();
    }
    let frac = frac.filter(|frac| *frac != "0");
    let (int, frac) = match frac {
        Some(frac) => round_fraction(int, frac),
        None => (int.to_string(), String::new()),
    };
    let mut grouped = String::with_capacity(int.len() + int.len() / 3);
    for (ix, ch) in int.chars().enumerate() {
        if ix > 0 && (int.len() - ix) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

/// A fraction as a headline number needs it: two digits or fewer are kept,
/// longer floats are rounded cleanly.
fn round_fraction(int: &str, frac: &str) -> (String, String) {
    if frac.len() <= 2 {
        return (int.to_string(), frac.to_string());
    }
    let places = if int.trim_start_matches('0').is_empty() {
        frac.len()
            .min(frac.bytes().take_while(|&b| b == b'0').count() + 3)
    } else {
        2
    };
    let Ok(value) = format!("{int}.{frac}").parse::<f64>() else {
        return (int.to_string(), frac.to_string());
    };
    let rounded = format!("{value:.places$}");
    let (int, frac) = rounded.split_once('.').unwrap_or((&rounded, ""));
    (int.to_string(), frac.trim_end_matches('0').to_string())
}

fn missing_column(name: &str, result: &QueryResult) -> Words {
    let available = result
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Words::keyed("page.missing_column_named", &[name, &available])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{ColumnKind, ColumnMeta};

    /// What a keyed message is filled with.
    fn args(words: Option<Words>) -> Vec<String> {
        match words {
            Some(Words::Keyed { args, .. }) => args,
            other => panic!("not a keyed message: {other:?}"),
        }
    }

    fn block(kind: &str) -> Block {
        Block { name: "p".into(), kind: kind.into(), query: "q".into(), ..Block::default() }
    }

    fn column(name: &str, kind: ColumnKind) -> ColumnMeta {
        ColumnMeta {
            name: name.into(),
            kind,
        }
    }

    fn result(columns: Vec<ColumnMeta>, rows: Vec<Vec<&str>>) -> QueryResult {
        QueryResult {
            columns,
            rows: rows
                .into_iter()
                .map(|row| row.into_iter().map(str::to_string).collect())
                .collect(),
            truncated: false,
            graph: None,
        }
    }

    #[test]
    fn a_failed_query_carries_its_error() {
        let prepared = prepare(
            &block("table"),
            Some(&Err::<QueryResult, _>(Words::plain("boom"))),
        );
        assert_eq!(prepared.failure, Some(Words::plain("boom")));
    }

    #[test]
    fn a_card_shows_its_first_row_grouped() {
        let data = || {
            Ok(result(
                vec![
                    column("label", ColumnKind::Text),
                    column("total", ColumnKind::Numeric),
                ],
                vec![vec!["all", "1859708"], vec!["more", "2"]],
            ))
        };
        let card = |value: Option<&str>| Block {
            value: value.map(str::to_string),
            ..block("card")
        };
        let shown = prepare(&card(Some("total")), Some(&data()));
        assert_eq!(shown.card.as_deref(), Some("1,859,708"));
        assert!(shown.notice.is_some(), "a second row is said, not shown");
        let first = prepare(&card(None), Some(&data()));
        assert_eq!(first.card.as_deref(), Some("all"));
        let missing = prepare(&card(Some("nope")), Some(&data()));
        assert_eq!(args(missing.failure), ["nope", "label, total"]);
    }

    #[test]
    fn a_card_note_is_words_or_its_rows_cell() {
        let data = || {
            Ok(result(
                vec![
                    column("n", ColumnKind::Numeric),
                    column("day", ColumnKind::Text),
                ],
                vec![vec!["2999", "Sat, Jul 11"]],
            ))
        };
        let card = |note: Note| Block {
            value: Some("n".into()),
            note: Some(note),
            tone: Some("accent".into()),
            ..block("card")
        };
        let from_column = prepare(&card(Note::Column("day".into())), Some(&data()));
        assert_eq!(from_column.note.as_deref(), Some("Sat, Jul 11"));
        assert_eq!(from_column.tone.as_deref(), Some("accent"));
        let words = prepare(&card(Note::Text("All riders".into())), Some(&data()));
        assert_eq!(words.note.as_deref(), Some("All riders"));
        let missing = prepare(&card(Note::Column("nope".into())), Some(&data()));
        assert_eq!(args(missing.failure)[0], "nope");
    }

    #[test]
    fn a_text_panel_needs_no_result() {
        let text = Block {
            query: String::new(),
            text: Some("24 stations".into()),
            ..block("text")
        };
        let shown = prepare::<QueryResult>(&text, None);
        assert!(shown.failure.is_none(), "{:?}", shown.failure);
        assert_eq!(
            shown.title, "",
            "no title is no heading, not the block's name"
        );
        assert_eq!(shown.text.as_deref(), Some("24 stations"));
    }

    #[test]
    fn only_plain_numbers_are_grouped() {
        assert_eq!(group_thousands("1234567.891"), "1,234,567.89");
        assert_eq!(group_thousands("11439704.020000005"), "11,439,704.02");
        assert_eq!(group_thousands("12.50"), "12.50");
        assert_eq!(group_thousands("79455942.0"), "79,455,942");
        assert!(is_year_column("year") && is_year_column("Fiscal_Year"));
        assert!(is_year_column("yr") && !is_year_column("yearly_total"));
        assert_eq!(group_thousands("12.00"), "12.00");
        assert_eq!(group_thousands("-0.000123456"), "-0.000123");
        assert_eq!(group_thousands("999999.999"), "1,000,000");
        assert_eq!(group_thousands("3.10000001"), "3.1");
        assert_eq!(group_thousands("-1000"), "-1,000");
        assert_eq!(group_thousands("999"), "999");
        assert_eq!(group_thousands("1e10"), "1e10");
        assert_eq!(group_thousands("2026-09-30"), "2026-09-30");
        assert_eq!(group_thousands(""), "");
    }
}
