//! A plot's data, derived from its query's result once.
//!
//! Supported workbench plot types:
//! - `graph`: nodes and relationships rendered on `GraphCanvas`;
//! - `table`: tabular grid rendered directly from `QueryResult`;
//! - `card`: one headline value from the first row, with an optional note/tone;
//! - `text`: static heading and body copy without a query.
//!
//! Legacy BI/map/timeline plot types (`line`, `bar`, `area`, `scatter`, `pie`,
//! `map`, `timeline`) degrade gracefully to a table fallback with a notice so
//! existing `.dash` files remain usable without crashing.

use std::sync::Arc;

use gpui_kit::SharedString;

use super::model::{Note, Plot};
use crate::i18n::{tr, trf};
use crate::query::QueryResult;

/// Everything one plot needs to render, or why it cannot.
#[derive(Debug)]
pub struct PreparedPlot {
    /// The plot block's name, unique after validation; the view keys on it.
    pub name: String,
    /// `title` when written, the plot's name otherwise.
    pub title: String,
    pub kind: String,
    /// The query block this plot draws; the view keys tables by it.
    pub query: String,
    /// A `card`'s value, ready to show.
    pub card: Option<SharedString>,
    /// The line under a `card`'s value: the spec's words, or its column's
    /// value from the card's row.
    pub note: Option<SharedString>,
    /// A `card`'s tone, as the spec names it.
    pub tone: Option<String>,
    /// A `text` panel's words under its title.
    pub text: Option<SharedString>,
    /// A `graph`'s nodes and relationships, and the node property it
    /// captions and groups them by.
    pub graph: Option<Arc<khonsu_core::GraphData>>,
    /// Rows the graph was drawn from when the query returned more than the
    /// dashboard keeps: the panel says the graph is cut, not whole.
    pub graph_rows_cut: Option<usize>,
    pub caption: Option<String>,
    pub group: Option<String>,
    /// A `graph`'s `labels` and `highlight`, as the spec names them.
    pub labels: Option<String>,
    pub highlight: Option<String>,
    /// A `graph`'s `color`, `colors` and `size`.
    pub style: crate::ui::canvas::NodeStyle,
    /// Grid columns the plot spans, default applied.
    pub width: u8,
    /// True when this plot declared a legacy BI/map/timeline type and
    /// degrades to a table view with an informational notice.
    pub legacy_fallback: bool,
    /// Additional note shown beside the title or under a card.
    pub notice: Option<String>,
    /// Why there is nothing to draw: the query failed, or a column the plot
    /// names is not in the result.
    pub failure: Option<String>,
}

impl PreparedPlot {
    /// Whether this plot renders using the table grid (native `table` or a
    /// legacy BI/map plot falling back to a table).
    pub fn shows_table(&self) -> bool {
        self.kind == "table" || self.legacy_fallback
    }
}

/// Prepare one plot from its query's result. `table` plots and legacy fallback
/// plots render the result grid directly; a plot whose query failed carries
/// the failure instead of data.
pub(crate) fn prepare<R: std::borrow::Borrow<QueryResult>>(
    plot: &Plot,
    result: Option<&Result<R, String>>,
) -> PreparedPlot {
    let base = |failure: Option<String>| PreparedPlot {
        name: plot.name.clone(),
        title: plot.title.clone().unwrap_or_else(|| plot.name.clone()),
        kind: plot.kind.clone(),
        query: plot.query.clone(),
        card: None,
        note: None,
        tone: plot.tone.clone(),
        text: None,
        graph: None,
        graph_rows_cut: None,
        caption: plot.caption.clone(),
        group: plot.group.clone(),
        labels: plot.labels.clone(),
        highlight: plot.highlight.clone(),
        style: if plot.kind == "graph" {
            crate::ui::canvas::NodeStyle {
                color: plot.color.clone(),
                colors: plot.colors.clone(),
                size: plot.size.clone(),
            }
        } else {
            Default::default()
        },
        width: plot.width(),
        legacy_fallback: false,
        notice: None,
        failure,
    };

    if plot.kind == "text" {
        return PreparedPlot {
            // A text panel without a title is its words alone, not its name.
            title: plot.title.clone().unwrap_or_default(),
            text: plot
                .text
                .as_deref()
                .map(|text| SharedString::from(dedent(text))),
            ..base(None)
        };
    }

    let Some(result) = result else {
        return base(Some(trf("dashboard.query_missing", &[&plot.query])));
    };
    let result: &QueryResult = match result {
        Ok(result) => result.borrow(),
        Err(error) => return base(Some(error.clone())),
    };

    if plot.kind == "table" {
        return base(None);
    }

    if plot.kind == "graph" {
        return PreparedPlot {
            graph: result.graph.clone().map(Arc::new),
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

    if plot.kind == "card" {
        let ix = match plot.value.as_deref() {
            Some(name) => match column(name) {
                Some(ix) => ix,
                None => return base(Some(missing_column(name, result))),
            },
            None if result.columns.is_empty() => {
                return base(Some(missing_column("value", result)))
            }
            None => 0,
        };
        let note = match &plot.note {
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
                (result.rows.len() > 1).then(|| {
                    trf(
                        "dashboard.card.first_row",
                        &[&result.rows.len().to_string()],
                    )
                }),
            ),
            None => (
                "—".to_string(),
                Some(tr("dashboard.card.no_rows").to_string()),
            ),
        };
        return PreparedPlot {
            card: Some(SharedString::from(value)),
            note: note.map(SharedString::from),
            notice,
            ..base(None)
        };
    }

    // Legacy BI/map/timeline plot types degrade cleanly to a table view.
    let notice = Some(trf("dashboard.legacy_plot", &[&plot.kind]));
    PreparedPlot {
        legacy_fallback: true,
        notice,
        ..base(None)
    }
}

/// A text panel's words without the indentation every line shares: a
/// heredoc indented to sit inside its block keeps it otherwise, on every line
/// but the first.
fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.trim_matches('\n').lines().collect();
    // The first line arrives trimmed — the heredoc's text starts at its first
    // word — so the indentation to take off is the rest's.
    let common = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .enumerate()
        .map(|(ix, line)| {
            let line = if ix == 0 {
                line.trim_start()
            } else {
                line.get(common..).unwrap_or(line.trim_start())
            };
            line.trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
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

fn missing_column(name: &str, result: &QueryResult) -> String {
    let available = result
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    trf("dashboard.missing_column_named", &[name, &available])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{ColumnKind, ColumnMeta};

    fn plot(kind: &str) -> Plot {
        Plot {
            name: "p".into(),
            kind: kind.into(),
            query: "q".into(),
            x: String::new(),
            y: None,
            series: None,
            title: None,
            lat: None,
            lng: None,
            color: None,
            size: None,
            size_scale: None,
            tooltip: None,
            value: None,
            note: None,
            tone: None,
            text: None,
            caption: None,
            group: None,
            labels: None,
            highlight: None,
            colors: Vec::new(),
            width: None,
            line: 1,
            col: 1,
            span: (0, 4),
            name_span: (5, 8),
        }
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
            &plot("table"),
            Some(&Err::<QueryResult, _>("boom".to_string())),
        );
        assert_eq!(prepared.failure.as_deref(), Some("boom"));
    }

    #[test]
    fn legacy_bi_and_map_plots_degrade_to_table_fallback() {
        let data = Ok(result(
            vec![
                column("service", ColumnKind::Text),
                column("hosts", ColumnKind::Numeric),
            ],
            vec![vec!["web", "3"]],
        ));
        for kind in ["bar", "line", "area", "scatter", "pie", "map", "timeline"] {
            let prepared = prepare(&plot(kind), Some(&data));
            assert_eq!(prepared.failure, None, "{kind} should not crash or fail");
            assert!(prepared.legacy_fallback, "{kind} should fall back");
            assert!(prepared.shows_table(), "{kind} should render as table");
            assert!(
                prepared.notice.as_deref().is_some_and(|n| n.contains(kind)),
                "{kind}: {:?}",
                prepared.notice
            );
        }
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
        let card = |value: Option<&str>| Plot {
            value: value.map(str::to_string),
            ..plot("card")
        };
        let shown = prepare(&card(Some("total")), Some(&data()));
        assert_eq!(shown.card.as_ref().map(|c| c.as_ref()), Some("1,859,708"));
        assert_eq!(shown.width, 3, "a card is a quarter row by default");
        assert!(shown.notice.is_some(), "a second row is said, not shown");
        let first = prepare(&card(None), Some(&data()));
        assert_eq!(first.card.as_ref().map(|c| c.as_ref()), Some("all"));
        let missing = prepare(&card(Some("nope")), Some(&data()));
        assert!(missing.failure.unwrap().contains("nope"));
        assert_eq!(prepare(&plot("table"), Some(&data())).width, 12);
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
        let card = |note: Note| Plot {
            value: Some("n".into()),
            note: Some(note),
            tone: Some("accent".into()),
            ..plot("card")
        };
        let from_column = prepare(&card(Note::Column("day".into())), Some(&data()));
        assert_eq!(from_column.note.as_deref(), Some("Sat, Jul 11"));
        assert_eq!(from_column.tone.as_deref(), Some("accent"));
        let words = prepare(&card(Note::Text("All riders".into())), Some(&data()));
        assert_eq!(words.note.as_deref(), Some("All riders"));
        let missing = prepare(&card(Note::Column("nope".into())), Some(&data()));
        assert!(missing.failure.unwrap().contains("nope"));
    }

    #[test]
    fn a_text_panel_needs_no_result() {
        let text = Plot {
            query: String::new(),
            text: Some("24 stations".into()),
            ..plot("text")
        };
        let shown = prepare::<QueryResult>(&text, None);
        assert!(shown.failure.is_none(), "{:?}", shown.failure);
        assert_eq!(
            shown.title, "",
            "no title is no heading, not the plot's name"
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
        assert_eq!(
            dedent("Annual CO2.\n  Land use is out.\n"),
            "Annual CO2.\nLand use is out."
        );
        assert_eq!(dedent("a\n    b\n      c"), "a\nb\n  c");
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
