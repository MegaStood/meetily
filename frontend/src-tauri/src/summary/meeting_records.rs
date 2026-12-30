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

/// The question for one part of the transcript. `language` is the English
/// name of the transcript's language, when it is known.
///
/// The records come before the notes and in the transcript's own language:
/// written after or in English, names were romanized or replaced by the
/// speaker's. The speaker has a field of its own for the same reason.
pub fn part_prompt(notes_rule: &str, language: Option<&str>, part: &str) -> String {
    let language = language.unwrap_or("the language of the transcript");
    format!(
        "Read the following part of a meeting transcript and answer in exactly this form:\n\n\
{DECISIONS}\n[mm:ss] | the decision | the reason, or -\n\n\
{TASKS}\n[mm:ss] | speaker of that line | person who has to do it | the task | due date, or -\n\n\
{NOTES}\nA concise but comprehensive summary of this part: topics, arguments, problems, and who said what. {notes_rule}\n\n\
Rules:\n\
- One line for every decision and every task in this part. Do not merge or leave out any.\n\
- A decision is a choice the meeting clearly settled, in words like \"it is decided\". A task is something a person was asked to do or promised to do. Opinions, questions, suggestions, wishes to wait and reports that nothing changed are neither. Many parts have no decision at all.\n\
- [mm:ss] is the time at the start of the transcript line where it was said.\n\
- When the speaker asks somebody by name, that name is the person who has to do it. When the speakers take on a task themselves, write \"self\".\n\
- Write DECISIONS and TASKS in {language}, with names, codes, numbers and dates copied exactly as in the transcript. Do not add a year or month that was not said.\n\
- Keep the three headings exactly as above, in English.\n\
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
        let lines = sections(answer)?;
        let spoken = lines_by_time(transcript_part);
        let quote = |time: &Option<String>| {
            time.as_ref().and_then(|t| spoken.get(t.as_str())).cloned()
        };
        // A time that is not in this part was made up.
        let known = |time: Option<String>| time.filter(|t| spoken.contains_key(t.as_str()));
        let decisions = lines.decisions
            .iter()
            .filter_map(|line| {
                let (time, fields) = record_fields(line)?;
                let time = known(time);
                let quote_text = quote(&time);
                // Some answers name the speaker first, as for the tasks.
                let mut said = fields
                    .iter()
                    .flatten()
                    .skip_while(|f| is_speaker(f, quote_text.as_deref()));
                // Without a usable text, what was said at that time still
                // tells the decision.
                let text = said.next().or(quote_text.as_ref())?.clone();
                Some(Decision {
                    quote: quote_text.clone(),
                    time,
                    text,
                    reason: said.next().cloned(),
                })
            })
            .collect();
        let tasks = lines.tasks
            .iter()
            .filter_map(|line| {
                let (time, fields) = record_fields(line)?;
                let time = known(time);
                let quote = quote(&time);
                let first = fields.first()?.as_deref();
                let starts_with_speaker = fields.len() >= 4
                    || fields.len() > 1 && first.is_none_or(|f| is_speaker(f, quote.as_deref()));
                let (speaker, rest) = if starts_with_speaker {
                    (first.map(str::to_string), &fields[1..])
                } else {
                    (None, &fields[..])
                };
                let (owner, text, due) = match rest {
                    // A lone field is the task; its owner was left out.
                    [text] => (None, text.clone(), None),
                    [owner, text, more @ ..] => {
                        (owner.clone(), text.clone(), more.first().cloned().flatten())
                    }
                    [] => return None,
                };
                let speaker = speaker.or_else(|| speaker_of(quote.as_deref()?));
                let owner = owner.filter(|o| !is_self(o)).or(speaker);
                let around = time.as_deref().map(|t| said_around(transcript_part, t));
                let due = due.and_then(|d| spoken_due(&d, around.as_deref()));
                Some(Task { quote, time, owner, text: text?, due })
            })
            .collect();
        Some(Self {
            notes: lines.notes.join("\n").trim().to_string(),
            decisions,
            tasks,
        })
    }

    /// An answer that does not have the expected form, kept as notes.
    pub fn from_notes(answer: &str) -> Self {
        Self { notes: answer.trim().to_string(), ..Self::default() }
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

struct Sections<'a> {
    decisions: Vec<&'a str>,
    tasks: Vec<&'a str>,
    notes: Vec<&'a str>,
}

/// Finds the three sections. The model sometimes translates the headings, so
/// their order counts, not their words.
fn sections(answer: &str) -> Option<Sections<'_>> {
    let mut found: Vec<Vec<&str>> = Vec::new();
    for line in answer.lines() {
        let is_heading = line.trim_start().starts_with("# ") || title_text(line).is_some();
        if is_heading && found.len() < 3 {
            found.push(Vec::new());
        } else if let Some(section) = found.last_mut() {
            section.push(line);
        }
    }
    let [decisions, tasks, notes] = <[Vec<&str>; 3]>::try_from(found).ok()?;
    Some(Sections { decisions, tasks, notes })
}

/// The speaker's name at the start of a transcript line (`Speaker 2: ...`).
fn speaker_of(spoken: &str) -> Option<String> {
    let (name, _) = spoken.split_once(": ")?;
    (name.chars().count() <= 40).then(|| name.trim().to_string())
}

fn is_speaker(field: &str, spoken: Option<&str>) -> bool {
    field.to_lowercase().starts_with("speaker")
        || spoken.and_then(speaker_of).is_some_and(|name| name == field)
}

/// The due date, unless it holds a number that was not said: the model
/// sometimes makes up a month or year ("2024-04-04" for "the 4th").
fn spoken_due(due: &str, spoken: Option<&str>) -> Option<String> {
    let due = ["或 -", "或-", "or -", "または -"]
        .iter()
        .find_map(|rest| due.strip_suffix(rest))
        .unwrap_or(due)
        .trim_end_matches([',', '，', '、', ' ']);
    if let Some(spoken) = spoken {
        let said = numbers(spoken);
        if numbers(due).iter().any(|n| !said.contains(n)) {
            return None;
        }
    }
    (!due.is_empty()).then(|| due.to_string())
}

/// The whole numbers in a text, without leading zeros.
fn numbers(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .map(|n| n.trim_start_matches('0'))
        .collect()
}

fn is_self(owner: &str) -> bool {
    matches!(
        owner.to_lowercase().as_str(),
        "self" | "自己" | "本人" | "我" | "自分" | "私"
    )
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
    // Table rulers carry no record.
    if !rest.chars().any(char::is_alphanumeric) {
        return None;
    }
    let fields = rest
        .split('|')
        .map(without_label)
        .filter(|f| !is_form_text(f))
        .map(|f| Some(f.to_string()).filter(|f| !f.is_empty() && !is_nothing(f)))
        .collect();
    Some((time, fields))
}

/// Words of the form in [`part_prompt`] that the model copied instead of
/// (or next to) its answer.
fn is_form_text(field: &str) -> bool {
    matches!(
        field.to_lowercase().as_str(),
        "the decision" | "the reason" | "speaker of that line" | "person who has to do it" | "the task" | "due date"
    )
}

/// `DECISION: use plan A` and `Due date: the 6th` without their label.
fn without_label(field: &str) -> &str {
    let field = field.trim();
    for label in ["decision:", "reason:", "task:", "due date:", "due:", "owner:"] {
        if field.get(..label.len()).is_some_and(|start| start.eq_ignore_ascii_case(label)) {
            return field[label.len()..].trim();
        }
    }
    field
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

/// What was said at `time` and shortly before and after it, because a due
/// date is often agreed in the next line. Without times and speakers.
fn said_around(transcript: &str, time: &str) -> String {
    const LINES: usize = 3;
    let said: Vec<(String, &str)> = transcript
        .lines()
        .filter_map(|line| {
            let found = TIMESTAMP.captures(line).filter(|f| f.get(0).is_some_and(|m| m.start() == 0))?;
            let rest = line[found.get(0)?.end()..].trim();
            Some((normal_time(&found[1]), rest.split_once(": ").map_or(rest, |(_, text)| text)))
        })
        .collect();
    let Some(at) = said.iter().position(|(t, _)| t == time) else {
        return String::new();
    };
    let range = at.saturating_sub(LINES)..(at + LINES + 1).min(said.len());
    said[range].iter().map(|(_, text)| *text).collect::<Vec<_>>().join(" ")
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

    const ANSWER: &str = "### DECISIONS\n\
- [3:07] | Use plan GN-801 for the new warehouse | -\n\n### TASKS\n\
| [104:05] | Speaker 1 | 王伟 | Hand in budget file XL-542 | the 12th |\n\
[99:99] | - | 李娜 | Call the supplier | -\n\n### NOTES\nThey discussed the warehouse.";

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
        let part = PartSummary::parse("### DECISIONS\nnone\n### TASKS\nNone.\n### NOTES\nx", "").unwrap();
        assert!(part.decisions.is_empty() && part.tasks.is_empty());
        assert_eq!(PartSummary::parse("Just a summary.", ""), None);
        assert_eq!(PartSummary::parse("### DECISIONS\nnone\n### NOTES\nx", ""), None);
    }

    /// Forms the model really used, seen with Qwen 3.5 4B.
    #[test]
    fn the_owner_is_found_in_every_form_the_model_uses() {
        let owner_and_text = |line: &str| {
            let answer = format!("### 决策\nnone\n### 任务\n{line}\n### 笔记\nx");
            let task = PartSummary::parse(&answer, PART).unwrap().tasks.remove(0);
            (task.owner.unwrap(), task.text)
        };
        let named = ("王伟".to_string(), "交文件".to_string());
        assert_eq!(owner_and_text("[104:05] | Speaker 1 | 王伟 | 交文件 | -"), named);
        assert_eq!(owner_and_text("104:05 | Speaker 1 | 王伟 | 交文件 -").0, "王伟");
        assert_eq!(owner_and_text("[104:05] | 王伟 | 交文件 | 12号之前"), named);
        assert_eq!(owner_and_text("[104:05] | - | 王伟 | 交文件"), named);
        let own = ("Speaker 2".to_string(), "发会议纪要".to_string());
        assert_eq!(owner_and_text("[03:20] | Speaker 2 | - | 发会议纪要"), own);
        assert_eq!(owner_and_text("[03:20] | Speaker 2 | self | 发会议纪要 | -"), own);
        assert_eq!(owner_and_text("[03:20] | Speaker 2 | Speaker 2 | 发会议纪要 | -"), own);
        assert_eq!(owner_and_text("[03:20] | self | 发会议纪要 | -"), own);
    }

    #[test]
    fn made_up_due_dates_are_dropped() {
        let said = Some("Speaker 4: 陈静，请你在4号之前把预算调整的文件DD-118交上来");
        for made_up in ["2024-04-04 (inferred from \"4 号\" context)", "04-00", "02-04"] {
            assert_eq!(spoken_due(made_up, said), None, "{made_up}");
        }
        assert_eq!(spoken_due("4 号，或 -", said).as_deref(), Some("4 号"));
        assert_eq!(spoken_due("4 号", said).as_deref(), Some("4 号"));
        assert_eq!(spoken_due("next week", said).as_deref(), Some("next week"));
        assert_eq!(spoken_due("May 4", None).as_deref(), Some("May 4"));
    }

    #[test]
    fn a_due_date_agreed_in_the_next_line_is_kept() {
        let part = "[00:10] Speaker 1: 王伟，请交文件。\n[00:14] Speaker 2: 什么时候？\n[00:16] Speaker 1: 9号之前。";
        assert_eq!(spoken_due("9号", Some(&said_around(part, "00:10"))).as_deref(), Some("9号"));
        assert_eq!(spoken_due("02-09", Some(&said_around(part, "00:10"))), None);
    }

    #[test]
    fn a_decision_may_name_its_speaker_first() {
        let answer = "### DECISIONS\n[03:07] | Speaker 1 | - | 采用GN-801\n### TASKS\nnone\n### NOTES\nx";
        let part = PartSummary::parse(answer, PART).unwrap();
        assert_eq!(part.decisions[0].text, "采用GN-801");
    }

    #[test]
    fn copied_form_words_do_not_replace_the_decision() {
        let answer = "### DECISIONS\n[03:07] | the decision | 采用GN-801\n[03:07] | the decision | -\n\
[03:07] | DECISION: 采用GN-801 | -\n### TASKS\n[03:20] | Speaker 2 | 王伟 | the task | 交文件 | Due date: 12号\n### NOTES\nx";
        let part = PartSummary::parse(answer, PART).unwrap();
        assert_eq!(part.decisions[0].text, "采用GN-801");
        assert!(part.decisions[1].text.contains("GN-801的方案"));
        assert_eq!(part.decisions[2].text, "采用GN-801");
        assert_eq!(part.tasks[0].text, "交文件");
        assert_eq!(part.tasks[0].due.as_deref(), Some("12号"));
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
