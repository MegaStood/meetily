//! Decisions and tasks of a long meeting, carried into the report by code.
//!
//! A long transcript is summarized part by part. The model lists the decisions
//! and tasks of each part reliably, but drops many when it writes the final
//! report from those lists. So the report sections that hold decisions or
//! tasks are filled here, and the model only writes the other sections.

use std::collections::HashMap;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::summary::templates::{Template, TemplateSection};

const NOTES: &str = "### NOTES";
const DECISIONS: &str = "### DECISIONS";
const TASKS: &str = "### TASKS";
const NOTHING_NOTED: &str = "None noted in this section.";
const UNKNOWN: &str = "—";
const QUOTE_CHARS: usize = 120;

static TIMESTAMP: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[?(\d{1,4}:\d{2}(?::\d{2})?)\]?").unwrap());
static QUOTE_MARK: Lazy<Regex> = Lazy::new(|| Regex::new(r"`?quote-(\d+)`?").unwrap());

/// The question for one part of the transcript.
pub fn part_prompt(language_rule: &str, part: &str) -> String {
    format!(
        "{language_rule}\n\nRead the following part of a meeting transcript and answer in exactly this form:\n\n\
{NOTES}\nA concise but comprehensive summary of this part: topics, arguments, problems, and who said what.\n\n\
{DECISIONS}\n[mm:ss] | the decision | the reason, or -\n\n\
{TASKS}\n[mm:ss] | owner | the task | due date, or -\n\n\
Rules:\n\
- One line for every decision and every task in this part. Do not merge or leave out any.\n\
- A decision is something the meeting settled. A task is something a person was asked to do or agreed to do. Opinions, questions and suggestions are neither.\n\
- [mm:ss] is the time at the start of the transcript line where it was said.\n\
- The owner is the person who has to do the task, not the person who asks for it.\n\
- Write DECISIONS and TASKS in the language of the transcript; only NOTES are in English.\n\
- Copy names, codes, numbers and dates exactly as they are written in the transcript. Do not translate names, and do not add a year or month that was not said.\n\
- If there is no decision or no task, write \"none\" under that heading.\n\
- Output only the three sections, without reasoning or commentary.\n\n\
<transcript_chunk>\n{part}\n</transcript_chunk>"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub time: Option<String>,
    pub text: String,
    pub reason: Option<String>,
    pub quote: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub time: Option<String>,
    pub owner: Option<String>,
    pub text: String,
    pub due: Option<String>,
    pub quote: Option<String>,
}

/// What the model said about one part, or about all parts together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartSummary {
    pub notes: String,
    pub decisions: Vec<Decision>,
    pub tasks: Vec<Task>,
}

impl PartSummary {
    /// Reads an answer to [`part_prompt`]. `None` when the headings are
    /// missing, so that the caller can ask again.
    pub fn parse(answer: &str, transcript_part: &str) -> Option<Self> {
        let mut section = None;
        let mut seen = [false; 3];
        let mut lines: [Vec<&str>; 3] = Default::default();
        for line in answer.lines() {
            if let Some(index) = heading_index(line) {
                section = Some(index);
                seen[index] = true;
            } else if let Some(index) = section {
                lines[index].push(line);
            }
        }
        if seen != [true; 3] {
            return None;
        }
        let spoken = lines_by_time(transcript_part);
        let quote = |time: &Option<String>| {
            time.as_ref().and_then(|t| spoken.get(t.as_str())).cloned()
        };
        // A time that is not in this part was made up.
        let known = |time: Option<String>| time.filter(|t| spoken.contains_key(t.as_str()));
        let decisions = lines[1]
            .iter()
            .filter_map(|line| {
                let (time, fields) = record_fields(line)?;
                let time = known(time);
                Some(Decision {
                    quote: quote(&time),
                    time,
                    text: fields.first()?.clone()?,
                    reason: fields.get(1).cloned().flatten(),
                })
            })
            .collect();
        let tasks = lines[2]
            .iter()
            .filter_map(|line| {
                let (time, fields) = record_fields(line)?;
                let time = known(time);
                // A lone field is the task; its owner was left out.
                let (owner, text, due) = match fields.as_slice() {
                    [text] => (None, text.clone(), None),
                    [owner, text, rest @ ..] => {
                        (owner.clone(), text.clone(), rest.first().cloned().flatten())
                    }
                    [] => return None,
                };
                Some(Task { quote: quote(&time), time, owner, text: text?, due })
            })
            .collect();
        Some(Self {
            notes: lines[0].join("\n").trim().to_string(),
            decisions,
            tasks,
        })
    }

    pub fn merge(parts: Vec<Self>) -> Self {
        let mut all = Self::default();
        let mut notes = Vec::new();
        for part in parts {
            notes.push(part.notes);
            all.decisions.extend(part.decisions);
            all.tasks.extend(part.tasks);
        }
        all.notes = notes.join("\n---\n");
        all
    }

    /// The source text for the sections that the model writes.
    pub fn as_source(&self) -> String {
        let mut text = self.notes.clone();
        text.push_str(
            "\n---\nThe decisions and tasks below are already listed elsewhere in the report. \
             Use them as background only and do not write lists of them.\n\nDecisions:\n",
        );
        for d in &self.decisions {
            text.push_str(&format!("- {}\n", d.text));
        }
        text.push_str("\nTasks:\n");
        for t in &self.tasks {
            let owner = t.owner.as_deref().unwrap_or("someone");
            text.push_str(&format!("- {owner}: {}\n", t.text));
        }
        text
    }
}

fn heading_index(line: &str) -> Option<usize> {
    let line = line.trim();
    if !line.starts_with(['#', '*']) {
        return None;
    }
    match line.trim_matches(['#', '*', ':', ' ']).to_uppercase().as_str() {
        "NOTES" => Some(0),
        "DECISIONS" => Some(1),
        "TASKS" => Some(2),
        _ => None,
    }
}

/// Splits `[mm:ss] | a | b` into its time and fields. Empty fields and `-`
/// become `None`.
fn record_fields(line: &str) -> Option<(Option<String>, Vec<Option<String>>)> {
    let line = line.trim().trim_start_matches(['-', '*', '•']).trim();
    let line = line.trim_matches('|').trim();
    if line.is_empty() || is_nothing(line) {
        return None;
    }
    let (time, rest) = match TIMESTAMP.captures(line) {
        Some(found) if found.get(0)?.start() == 0 => {
            (Some(normal_time(&found[1])), &line[found.get(0)?.end()..])
        }
        _ => (None, line),
    };
    let rest = rest.trim().trim_start_matches('|');
    // Table rulers and repeated column titles carry no record.
    if !rest.chars().any(char::is_alphanumeric) || rest.trim_start().starts_with("the decision |") {
        return None;
    }
    let fields = rest
        .split('|')
        .map(|f| Some(f.trim().to_string()).filter(|f| !f.is_empty() && !is_nothing(f)))
        .collect();
    Some((time, fields))
}

fn is_nothing(text: &str) -> bool {
    let bare = text.trim_matches(['.', '*', '"', ' ', '[', ']']).to_lowercase();
    matches!(bare.as_str(), "" | "-" | "—" | "none" | "n/a")
}

/// `3:07` and `03:07` are the same moment.
fn normal_time(time: &str) -> String {
    format!("{time:0>5}")
}

/// What was said at each time, without the time and the speaker number.
fn lines_by_time(transcript: &str) -> HashMap<String, String> {
    let mut spoken: HashMap<String, String> = HashMap::new();
    for line in transcript.lines() {
        let Some(found) = TIMESTAMP.captures(line) else { continue };
        let whole = found.get(0).expect("group 0");
        if whole.start() != 0 {
            continue;
        }
        let text = line[whole.end()..].trim();
        let entry = spoken.entry(normal_time(&found[1])).or_default();
        if !entry.is_empty() {
            entry.push(' ');
        }
        entry.push_str(text);
    }
    spoken
}

fn shortened(text: &str) -> String {
    let mut short: String = text.chars().take(QUOTE_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordKind {
    Decisions,
    Tasks,
}

/// Which records a template section asks for, if any.
fn record_kind(section: &TemplateSection) -> Option<RecordKind> {
    if section.format != "list" {
        return None;
    }
    record_kind_of_title(&section.title)
}

fn record_kind_of_title(title: &str) -> Option<RecordKind> {
    let title = title.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| title.contains(w));
    if has(&["decision", "决定", "決定", "決策", "决策"]) {
        Some(RecordKind::Decisions)
    } else if has(&["action item", "next step", "task", "to-do", "todo", "行动项", "待办", "待辦", "アクション", "タスク"]) {
        Some(RecordKind::Tasks)
    } else {
        None
    }
}

/// The template without the sections that are filled by code.
pub fn template_for_model(template: &Template) -> Template {
    let mut rest = template.clone();
    rest.sections.retain(|s| record_kind(s).is_none());
    rest
}

/// A report whose transcript quotes are still short marks, so that a
/// translation cannot change what was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub markdown: String,
    quotes: Vec<String>,
}

impl Report {
    pub fn plain(markdown: String) -> Self {
        Self { markdown, quotes: Vec::new() }
    }

    /// Puts the quotes into `markdown`, which is this report or a translation
    /// of it.
    pub fn with_quotes(&self, markdown: &str) -> String {
        if self.quotes.is_empty() {
            return markdown.to_string();
        }
        QUOTE_MARK
            .replace_all(markdown, |found: &regex::Captures| {
                found[1]
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| self.quotes.get(i))
                    .cloned()
                    .unwrap_or_else(|| UNKNOWN.to_string())
            })
            .into_owned()
    }

    /// Adds the decision and task sections to the model's report, each at its
    /// place in the template.
    pub fn assemble(template: &Template, model_report: &str, records: &PartSummary) -> Self {
        let mut quotes = Vec::new();
        let titles: Vec<&str> = template.sections.iter().map(|s| s.title.as_str()).collect();
        let is_record = |i: usize| record_kind(&template.sections[i]).is_some();

        // The model may write a section of decisions or tasks although it was
        // not asked to, under the template's title or one of its own.
        let mut lines: Vec<String> = Vec::new();
        let mut skipping = false;
        for line in model_report.lines() {
            if let Some(title) = title_text(line) {
                skipping = match titles.iter().position(|t| is_title(line, t)) {
                    Some(i) => is_record(i),
                    None => record_kind_of_title(title).is_some(),
                };
            }
            if !skipping {
                lines.push(line.to_string());
            }
        }

        for (i, section) in template.sections.iter().enumerate() {
            let Some(kind) = record_kind(section) else { continue };
            let body = match kind {
                RecordKind::Decisions => decisions_markdown(section, &records.decisions, &mut quotes),
                RecordKind::Tasks => tasks_markdown(section, &records.tasks, &mut quotes),
            };
            let place = (i + 1..titles.len())
                .filter(|j| !is_record(*j))
                .find_map(|j| lines.iter().position(|line| is_title(line, titles[j])))
                .unwrap_or(lines.len());
            let mut block = vec![format!("**{}**", section.title), String::new()];
            block.extend(body);
            block.push(String::new());
            if place > 0 && !lines[place - 1].trim().is_empty() {
                block.insert(0, String::new());
            }
            lines.splice(place..place, block);
        }
        Self {
            markdown: lines.join("\n").trim().to_string(),
            quotes,
        }
    }
}

fn is_title(line: &str, title: &str) -> bool {
    title_text(line).is_some_and(|text| text.eq_ignore_ascii_case(title.trim()))
}

/// The text of a line that is a heading: `## Title` or `**Title**` alone.
/// The report's own title (`# Title`) is not one.
fn title_text(line: &str) -> Option<&str> {
    let line = line.trim();
    let is_heading = line.starts_with("##")
        || (line.starts_with("**") && line.trim_end_matches(':').ends_with("**") && line.matches("**").count() == 2);
    is_heading.then(|| line.trim_matches(['#', '*', ':', ' ']))
}

/// Column titles of the table a section asks for.
fn table_columns(section: &TemplateSection) -> Option<Vec<String>> {
    let format = section.item_format.as_ref().or(section.example_item_format.as_ref())?;
    let header = format.lines().next()?.trim();
    if !header.starts_with('|') {
        return None;
    }
    Some(header.trim_matches('|').split('|').map(|c| c.trim().to_string()).collect())
}

fn table(columns: &[String], rows: Vec<Vec<String>>) -> Vec<String> {
    let row = |cells: &[String]| format!("| {} |", cells.join(" | "));
    let mut lines = vec![row(columns), row(&vec!["---".to_string(); columns.len()])];
    lines.extend(rows.iter().map(|cells| row(cells)));
    lines
}

fn cell(value: Option<&str>) -> String {
    value.map_or_else(|| UNKNOWN.to_string(), |v| v.replace('|', "/"))
}

fn time_cell(time: &Option<String>) -> String {
    time.as_ref().map_or_else(|| UNKNOWN.to_string(), |t| format!("[{t}]"))
}

fn quote_cell(quote: &Option<String>, quotes: &mut Vec<String>) -> String {
    match quote {
        Some(text) => {
            quotes.push(shortened(&text.replace('|', "/")));
            format!("`quote-{}`", quotes.len() - 1)
        }
        None => UNKNOWN.to_string(),
    }
}

fn column_has(column: &str, words: &[&str]) -> bool {
    let column = column.to_lowercase();
    words.iter().any(|w| column.contains(w))
}

fn decisions_markdown(
    section: &TemplateSection,
    decisions: &[Decision],
    quotes: &mut Vec<String>,
) -> Vec<String> {
    if decisions.is_empty() {
        return vec![NOTHING_NOTED.to_string()];
    }
    let Some(columns) = table_columns(section) else {
        return decisions
            .iter()
            .map(|d| match &d.time {
                Some(time) => format!("- {} [{time}]", d.text),
                None => format!("- {}", d.text),
            })
            .collect();
    };
    let rows = decisions
        .iter()
        .map(|d| {
            columns
                .iter()
                .map(|column| match column {
                    c if column_has(c, &["time", "stamp"]) => time_cell(&d.time),
                    c if column_has(c, &["segment", "quote"]) => quote_cell(&d.quote, quotes),
                    c if column_has(c, &["decision"]) => cell(Some(&d.text)),
                    c if column_has(c, &["rationale", "reason"]) => cell(d.reason.as_deref()),
                    _ => UNKNOWN.to_string(),
                })
                .collect()
        })
        .collect();
    table(&columns, rows)
}

fn tasks_markdown(
    section: &TemplateSection,
    tasks: &[Task],
    quotes: &mut Vec<String>,
) -> Vec<String> {
    if tasks.is_empty() {
        return vec![NOTHING_NOTED.to_string()];
    }
    let Some(columns) = table_columns(section) else {
        return tasks
            .iter()
            .map(|t| {
                let owner = t.owner.as_ref().map_or(String::new(), |o| format!("**{o}**: "));
                let due = t.due.as_ref().map_or(String::new(), |d| format!(" ({d})"));
                let time = t.time.as_ref().map_or(String::new(), |t| format!(" [{t}]"));
                format!("- {owner}{}{due}{time}", t.text)
            })
            .collect();
    };
    let rows = tasks
        .iter()
        .map(|t| {
            columns
                .iter()
                .map(|column| match column {
                    c if column_has(c, &["time", "stamp"]) => time_cell(&t.time),
                    c if column_has(c, &["segment", "quote"]) => quote_cell(&t.quote, quotes),
                    c if column_has(c, &["owner"]) => cell(t.owner.as_deref()),
                    c if column_has(c, &["due"]) => cell(t.due.as_deref()),
                    c if column_has(c, &["task", "action"]) => cell(Some(&t.text)),
                    _ => UNKNOWN.to_string(),
                })
                .collect()
        })
        .collect();
    table(&columns, rows)
}

/// Whether a translation still has every table row and list item.
pub fn keeps_all_items(source: &str, translated: &str) -> bool {
    let count = |text: &str| {
        text.lines()
            .map(str::trim_start)
            .filter(|l| l.starts_with('|') || l.starts_with("- ") || l.starts_with("* "))
            .count()
    };
    count(translated) >= count(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PART: &str = "[03:07] Speaker 1: 好，那就这么定了，新仓库采用编号GN-801的方案。\n\
[03:20] Speaker 2: 嗯，明白。\n\
[104:05] Speaker 1: 王伟，请你在12号之前把预算调整的文件XL-542交上来，麻烦了。";

    const ANSWER: &str = "### NOTES\nThey discussed the warehouse.\n\n### DECISIONS\n\
- [3:07] | Use plan GN-801 for the new warehouse | -\n\n### TASKS\n\
| [104:05] | 王伟 | Hand in budget file XL-542 | the 12th |\n[99:99] | 李娜 | Call the supplier | -";

    fn section(title: &str, format: &str, item_format: Option<&str>) -> TemplateSection {
        TemplateSection {
            title: title.into(),
            instruction: "x".into(),
            format: format.into(),
            item_format: item_format.map(str::to_string),
            example_item_format: None,
        }
    }

    fn standard() -> Template {
        Template {
            name: "n".into(),
            description: "d".into(),
            sections: vec![
                section("Summary", "paragraph", None),
                section("Key Decisions", "list", None),
                section(
                    "Action Items",
                    "list",
                    Some("| **Owner** | Task | Due | Reference Transcript Segment | Segment Time stamp |\n| --- | --- | --- | --- | --- |"),
                ),
                section("Discussion Highlights", "paragraph", None),
            ],
        }
    }

    #[test]
    fn reads_records_and_finds_what_was_said() {
        let part = PartSummary::parse(ANSWER, PART).unwrap();
        assert_eq!(part.notes, "They discussed the warehouse.");
        assert_eq!(part.decisions.len(), 1);
        assert_eq!(part.decisions[0].time.as_deref(), Some("03:07"));
        assert_eq!(part.decisions[0].reason, None);
        assert_eq!(part.tasks[0].owner.as_deref(), Some("王伟"));
        assert_eq!(part.tasks[0].due.as_deref(), Some("the 12th"));
        assert!(part.tasks[0].quote.as_ref().unwrap().contains("王伟，请你在12号之前"));
        // A made-up time is dropped, the task itself is kept.
        assert_eq!(part.tasks[1].time, None);
        assert_eq!(part.tasks[1].text, "Call the supplier");
    }

    #[test]
    fn none_means_no_records_and_missing_headings_mean_ask_again() {
        let part = PartSummary::parse("### NOTES\nx\n### DECISIONS\nnone\n### TASKS\nNone.", "").unwrap();
        assert!(part.decisions.is_empty() && part.tasks.is_empty());
        assert_eq!(PartSummary::parse("Just a summary.", ""), None);
        assert_eq!(PartSummary::parse("### NOTES\nx\n### DECISIONS\nnone", ""), None);
    }

    #[test]
    fn report_holds_every_record_at_its_place() {
        let records = PartSummary::parse(ANSWER, PART).unwrap();
        let written = "# Title\n\n**Summary**\n\nText.\n\n**Discussion Highlights**\n\nMore.";
        let report = Report::assemble(&standard(), written, &records);
        let order: Vec<_> = ["**Summary**", "**Key Decisions**", "GN-801", "**Action Items**", "XL-542", "Call the supplier", "**Discussion Highlights**", "More."]
            .iter()
            .map(|t| report.markdown.find(t).unwrap_or_else(|| panic!("{t} missing:\n{}", report.markdown)))
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        assert!(!report.markdown.contains("麻烦了"));
        let full = report.with_quotes(&report.markdown);
        assert!(full.contains("| 王伟 | Hand in budget file XL-542 | the 12th | Speaker 1: 王伟，请你在12号之前把预算调整的文件XL-542交上来，麻烦了。 | [104:05] |"), "{full}");
    }

    #[test]
    fn a_record_section_written_by_the_model_is_replaced() {
        let records = PartSummary::default();
        let written = "# T\n\n**Summary**\n\nText.\n\n## Action Items\n\n- invented\n\n**Discussion Highlights**\n\nMore about **tasks**.\n\n**Tasks Assigned**\n\n- invented too\n\n### Risks\n\nLate parts.";
        let report = Report::assemble(&standard(), written, &records).markdown;
        assert!(!report.contains("invented"));
        assert_eq!(report.matches(NOTHING_NOTED).count(), 2);
        assert!(report.contains("More about **tasks**.") && report.contains("Late parts."));
    }

    #[test]
    fn sections_go_to_the_end_when_no_later_title_is_found() {
        let records = PartSummary::parse(ANSWER, PART).unwrap();
        let report = Report::assemble(&standard(), "# T\n\nFree text.", &records).markdown;
        assert!(report.starts_with("# T\n\nFree text.\n\n**Key Decisions**"));
        assert!(report.contains("XL-542"));
    }

    #[test]
    fn the_model_is_not_asked_for_record_sections() {
        let rest = template_for_model(&standard());
        let titles: Vec<_> = rest.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Summary", "Discussion Highlights"]);
    }

    #[test]
    fn unknown_columns_stay_empty() {
        let s = section("Action Items", "list", Some("| **Owner** | **Task** | **Priority** |\n| --- | --- | --- |"));
        let tasks = PartSummary::parse(ANSWER, PART).unwrap().tasks;
        let lines = tasks_markdown(&s, &tasks, &mut Vec::new());
        assert_eq!(lines[2], "| 王伟 | Hand in budget file XL-542 | — |");
    }

    #[test]
    fn a_translation_that_drops_a_row_is_noticed() {
        assert!(keeps_all_items("| a |\n| b |\n- c", "| 甲 |\n| 乙 |\n- 丙"));
        assert!(!keeps_all_items("| a |\n| b |", "| 甲 |"));
    }
}
