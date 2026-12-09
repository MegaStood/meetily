//! Error-rate and memory helpers for the probe report.

/// Normalise for scoring: lowercase, drop punctuation, keep CJK chars and
/// latin words. Returns tokens: each CJK char is one token, each latin/digit
/// run is one token (so mixed text gets a "mixed error rate").
pub fn tokenize_for_scoring(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if is_cjk(c) {
            flush(&mut word, &mut out);
            out.push(c.to_string());
        } else if c.is_alphanumeric() || c == '\'' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
        }
    }
    flush(&mut word, &mut out);
    out
}

fn flush(word: &mut String, out: &mut Vec<String>) {
    let w = word.trim_matches('\'');
    if !w.is_empty() {
        out.push(w.to_string());
    }
    word.clear();
}

pub fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// Levenshtein distance over tokens.
pub fn edit_distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(x != y);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Mixed error rate: WER for latin words, CER for CJK chars.
pub fn error_rate(reference: &str, hypothesis: &str) -> f64 {
    let r = tokenize_for_scoring(reference);
    let h = tokenize_for_scoring(hypothesis);
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    edit_distance(&r, &h) as f64 / r.len() as f64
}

/// Peak resident memory (VmHWM) of this process in MiB, Linux only.
pub fn peak_rss_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_hwm_kib(&status).map(|kib| kib as f64 / 1024.0)
}

pub fn parse_vm_hwm_kib(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_mixed_text() {
        assert_eq!(
            tokenize_for_scoring("我們用 Meetily, OK? It's fine."),
            vec!["我", "們", "用", "meetily", "ok", "it's", "fine"]
        );
    }

    #[test]
    fn edit_distance_basic() {
        assert_eq!(edit_distance(&['a', 'b', 'c'], &['a', 'c']), 1);
        assert_eq!(edit_distance::<char>(&[], &['x']), 1);
        assert_eq!(edit_distance(&['k', 'i', 't'], &['s', 'i', 't', 's']), 2);
    }

    #[test]
    fn error_rate_ignores_case_and_punctuation() {
        assert_eq!(error_rate("Hello, world!", "hello world"), 0.0);
        assert!((error_rate("你好世界", "你好世") - 0.25).abs() < 1e-9);
        assert_eq!(error_rate("", ""), 0.0);
    }

    #[test]
    fn parses_vm_hwm() {
        let s = "Name:\tx\nVmHWM:\t  123456 kB\nVmRSS:\t 1 kB\n";
        assert_eq!(parse_vm_hwm_kib(s), Some(123_456));
        assert_eq!(parse_vm_hwm_kib("nothing"), None);
    }
}
