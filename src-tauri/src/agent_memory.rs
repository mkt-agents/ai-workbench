//! 长期记忆：追加式 Markdown，项目一份、全局一份。
//!
//! 为什么用文件而不是表：记忆要能跟着仓库走（提交入库、review 时看得见），
//! 和 `.ai-workbench/context.md` 是同一套心智。写入只走 [`append`]，
//! 由 `remember` 工具触发，带体积与条数上限——记忆是提示，不是数据库。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};

/// 单份记忆文件上限（字节）：再大就会挤掉上下文预算。
pub(crate) const MAX_BYTES: usize = 32 * 1024;
/// 最多保留多少条。
pub(crate) const MAX_ENTRIES: usize = 200;
/// 单条注入时最多展示的字符数，防止一条超长记忆挤掉其它条目。
const ENTRY_MAX_CHARS: usize = 600;

fn dir_for(root: Option<&Path>, scope: &str) -> Result<PathBuf, String> {
    if scope == "global" {
        return Ok(crate::harness_config::global_dir());
    }
    let root = root.ok_or("项目记忆需要先选工作区")?;
    Ok(root.join(crate::harness_config::PROJECT_DIR))
}

/// 记忆文件位置（目前只有测试直接用它；`append` 内部复用同一规则）。
#[cfg(test)]
pub(crate) fn memory_path(root: Option<&Path>, scope: &str) -> Result<PathBuf, String> {
    Ok(dir_for(root, scope)?.join("memory.md"))
}

/// 追加一条记忆，返回写入的文件路径。
pub(crate) fn append(root: Option<&Path>, text: &str, scope: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("没有要记住的内容".into());
    }
    let dir = dir_for(root, scope)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("建记忆目录失败：{e}"))?;
    let path = dir.join("memory.md");
    let mut body = std::fs::read_to_string(&path).unwrap_or_default();
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    // 同一条事实重复 remember 时直接跳过，避免占满条数与字节额度。
    let wanted = normalize_fact(text);
    let duplicate = body
        .lines()
        .filter_map(parse_entry_line)
        .any(|(_, existing)| normalize_fact(&existing) == wanted);
    if duplicate {
        return Ok(path.to_string_lossy().into_owned());
    }
    // 一条一行：换行折成空格，免得一条记忆在文件里看起来像多条
    body.push_str(&format!(
        "- {}：{}\n",
        Local::now().format("%Y-%m-%d"),
        text.replace(['\r', '\n'], " ")
    ));
    std::fs::write(&path, trim_to_limits(&body)).map_err(|e| format!("写记忆失败：{e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

fn normalize_fact(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// 解析一行记忆：`- YYYY-MM-DD：内容`（兼容半角冒号、无日期、无项目符号的旧行）。
fn parse_entry_line(line: &str) -> Option<(Option<String>, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let body = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line)
        .trim();
    if body.is_empty() {
        return None;
    }
    let bytes = body.as_bytes();
    let looks_like_date = body.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    if looks_like_date && NaiveDate::parse_from_str(&body[..10], "%Y-%m-%d").is_ok() {
        let date = body[..10].to_string();
        let rest = body[10..].trim_start();
        let rest = rest
            .strip_prefix('：')
            .or_else(|| rest.strip_prefix(':'))
            .unwrap_or(rest)
            .trim();
        if !rest.is_empty() {
            return Some((Some(date), rest.to_string()));
        }
        return None;
    }
    Some((None, body.to_string()))
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
}

const EN_STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "have", "has", "was", "were", "are",
    "you", "your", "our", "please", "can", "could", "would", "should", "what", "when", "where",
    "which", "how", "why", "who", "not", "but", "into", "about", "there", "their", "them", "then",
    "than", "will", "just", "also", "its", "use", "using", "let", "make", "need", "want",
];

const ZH_STOPCHARS: &[char] = &[
    '的', '了', '吗', '呢', '吧', '啊', '是', '在', '我', '你', '他', '她', '它', '这', '那', '和',
    '与', '及', '就', '也', '都', '要', '请', '把', '给', '为', '对', '个', '有', '么', '呀', '着',
];

/// 轻量词面分词：ASCII 按词（≥2 字符），中文按连续汉字的二元组；去掉常见停用词。
fn query_tokens(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut ascii = String::new();
    let mut cjk: Vec<char> = Vec::new();
    fn flush_ascii(ascii: &mut String, out: &mut HashSet<String>) {
        let word = ascii.to_lowercase();
        if word.chars().count() >= 2 && !EN_STOPWORDS.contains(&word.as_str()) {
            out.insert(word);
        }
        ascii.clear();
    }
    fn flush_cjk(cjk: &mut Vec<char>, out: &mut HashSet<String>) {
        if cjk.len() == 1 {
            let c = cjk[0];
            if !ZH_STOPCHARS.contains(&c) {
                out.insert(c.to_string());
            }
        } else if cjk.len() > 1 {
            for pair in cjk.windows(2) {
                if !ZH_STOPCHARS.contains(&pair[0]) && !ZH_STOPCHARS.contains(&pair[1]) {
                    out.insert(pair.iter().collect::<String>());
                }
            }
        }
        cjk.clear();
    }
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk, &mut out);
            ascii.push(c.to_ascii_lowercase());
        } else if is_cjk(c) {
            flush_ascii(&mut ascii, &mut out);
            cjk.push(c);
        } else {
            flush_ascii(&mut ascii, &mut out);
            flush_cjk(&mut cjk, &mut out);
        }
    }
    flush_ascii(&mut ascii, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

/// 注入给模型的一条记忆（按得分从高到低排列）。
#[derive(Clone, Debug)]
pub(crate) struct MemoryEntry {
    pub scope: String,
    pub date: Option<String>,
    pub text: String,
    score: u32,
    order: usize,
}

fn date_ordinal(date: &str) -> Option<i32> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .map(|d| d.num_days_from_ce())
}

fn render_line(entry: &MemoryEntry) -> String {
    let scope = if entry.scope == "global" { "全局" } else { "项目" };
    let body: String = if entry.text.chars().count() > ENTRY_MAX_CHARS {
        let mut cut: String = entry.text.chars().take(ENTRY_MAX_CHARS).collect();
        cut.push('…');
        cut
    } else {
        entry.text.clone()
    };
    match &entry.date {
        Some(date) => format!("- [{scope}] {date}：{body}"),
        None => format!("- [{scope}] {body}"),
    }
}

/// 从项目 / 全局两层记忆里挑出与本轮问题最相关、同时兼顾新近度的条目。
///
/// 打分：词面重叠（主）×100 + 新近度档（0–3）×2 + 项目层微加分（+1）。
/// 无查询词或无命中时自然回落到最新条目；每个非空层至少保留一条（预算允许时）。
/// `cap` 按最终渲染后的字符数计算，包含作用域、日期与项目符号。
pub(crate) fn select_memories(
    memories: &[crate::harness_config::LoadedText],
    ask: &str,
    cap: usize,
) -> Vec<MemoryEntry> {
    // 项目层优先参与去重（同文时保留项目版本）。
    let mut layers: Vec<&crate::harness_config::LoadedText> = memories.iter().collect();
    layers.sort_by_key(|layer| u8::from(layer.scope != "project"));
    let mut seen = HashSet::new();
    let mut raw: Vec<(String, Option<String>, String, usize)> = Vec::new();
    let mut order = 0usize;
    for layer in layers {
        for line in layer.text.lines() {
            let Some((date, text)) = parse_entry_line(line) else {
                continue;
            };
            if !seen.insert(normalize_fact(&text)) {
                continue;
            }
            raw.push((layer.scope.clone(), date, text, order));
            order += 1;
        }
    }
    if raw.is_empty() {
        return Vec::new();
    }
    let max_day = raw
        .iter()
        .filter_map(|(_, date, _, _)| date.as_deref().and_then(date_ordinal))
        .max();
    let query = query_tokens(ask);
    let mut entries: Vec<MemoryEntry> = raw
        .into_iter()
        .map(|(scope, date, text, order)| {
            let overlap = query.intersection(&query_tokens(&text)).count() as u32;
            let recency = match (date.as_deref().and_then(date_ordinal), max_day) {
                (Some(day), Some(max)) => {
                    let age = max - day;
                    if age <= 30 {
                        3
                    } else if age <= 180 {
                        2
                    } else if age <= 365 {
                        1
                    } else {
                        0
                    }
                }
                // 无日期的旧格式行按普通近期处理，最终用行号靠后的优先。
                _ => 1,
            };
            let scope_bonus = u32::from(scope == "project");
            MemoryEntry {
                scope,
                date,
                text,
                score: overlap * 100 + recency * 2 + scope_bonus,
                order,
            }
        })
        .collect();
    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.order.cmp(&a.order)));

    let mut chosen = vec![false; entries.len()];
    let mut used = 0usize;
    let take = |index: usize, used: &mut usize, chosen: &mut Vec<bool>| -> bool {
        let len = render_line(&entries[index]).chars().count();
        if *used + len > cap {
            return false;
        }
        *used += len;
        chosen[index] = true;
        true
    };
    // 先保证每个非空层至少有一条。
    for scope in ["project", "global"] {
        if let Some(index) = entries.iter().position(|entry| entry.scope == scope) {
            take(index, &mut used, &mut chosen);
        }
    }
    for index in 0..entries.len() {
        if !chosen[index] {
            take(index, &mut used, &mut chosen);
        }
    }
    entries
        .into_iter()
        .enumerate()
        .filter(|(index, _)| chosen[*index])
        .map(|(_, entry)| entry)
        .collect()
}

/// 渲染成注入系统提示的文本；与 `select_memories` 使用同一行格式，字符预算一致。
pub(crate) fn render_memories(entries: &[MemoryEntry]) -> String {
    entries
        .iter()
        .map(render_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// 超限时从最旧的条目开始丢（保留最近 `MAX_ENTRIES` 条与 `MAX_BYTES` 字节）。
fn trim_to_limits(body: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let mut kept: Vec<&str> = lines
        .iter()
        .rev()
        .take(MAX_ENTRIES)
        .rev()
        .copied()
        .collect();
    let mut text = format!("{}\n", kept.join("\n"));
    while text.len() > MAX_BYTES && kept.len() > 1 {
        kept.remove(0);
        text = format!("{}\n", kept.join("\n"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aw-memory-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn appends_one_line_per_fact() {
        let root = temp_dir("append");
        let first = append(Some(&root), "发布前先跑 npm run build", "project").unwrap();
        append(Some(&root), "多行\n内容", "project").unwrap();
        let body = std::fs::read_to_string(&first).unwrap();
        assert_eq!(body.lines().count(), 2);
        assert!(body.contains("发布前先跑 npm run build"));
        assert!(body.contains("多行 内容"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_text_is_rejected() {
        assert!(append(None, "   ", "project").is_err());
    }

    #[test]
    fn old_entries_are_dropped_first() {
        let body = (1..=MAX_ENTRIES + 20)
            .map(|i| format!("- 第 {i} 条"))
            .collect::<Vec<_>>()
            .join("\n");
        let trimmed = trim_to_limits(&body);
        assert_eq!(trimmed.lines().count(), MAX_ENTRIES);
        assert!(!trimmed.contains("第 1 条"));
        assert!(trimmed.contains(&format!("第 {} 条", MAX_ENTRIES + 20)));
    }

    #[test]
    fn global_scope_uses_the_global_dir() {
        let path = memory_path(None, "global").unwrap();
        assert!(path.ends_with("memory.md"));
        assert!(path.to_string_lossy().contains("harness"));
    }

    fn layer(scope: &str, text: &str) -> crate::harness_config::LoadedText {
        crate::harness_config::LoadedText {
            path: format!("{scope}/memory.md"),
            scope: scope.into(),
            text: text.into(),
            truncated: false,
        }
    }

    #[test]
    fn newest_relevant_entry_is_found_beyond_the_old_four_k_char_head() {
        let mut text = String::new();
        for i in 0..160 {
            text.push_str(&format!("- 2025-01-01：无关的旧条目编号 {i}，只用于占位。\n"));
        }
        text.push_str("- 2026-12-20：发布前必须运行 npm run build 并检查类型错误。\n");
        assert!(text.chars().count() > 4_000);
        let picked = select_memories(&[layer("project", &text)], "发布前需要做什么", 4_000);
        assert!(!picked.is_empty());
        assert!(picked[0].text.contains("npm run build"), "{:?}", picked[0]);
        let rendered = render_memories(&picked);
        assert!(rendered.contains("[项目] 2026-12-20"));
    }

    #[test]
    fn project_and_global_are_merged_and_deduplicated() {
        let project = layer("project", "- 2026-12-01：提交前跑 npm test\n- 2026-12-01：同一条事实\n");
        let global = layer("global", "- 2026-12-02：回答用简体中文\n- 2026-12-02：同一条事实\n");
        let picked = select_memories(&[global, project], "这个项目怎么提交", 4_000);
        assert!(picked.iter().any(|e| e.scope == "project" && e.text.contains("npm test")));
        assert!(picked.iter().any(|e| e.scope == "global" && e.text.contains("简体中文")));
        assert_eq!(picked.iter().filter(|e| e.text == "同一条事实").count(), 1);
        assert_eq!(picked.iter().find(|e| e.text == "同一条事实").unwrap().scope, "project");
        let rendered = render_memories(&picked);
        assert!(rendered.contains("[全局]"));
        assert!(rendered.contains("[项目]"));
    }

    #[test]
    fn without_a_match_the_newest_entries_win() {
        let text = "- 2024-01-01：很久以前的规则\n- 2026-12-20：最近的规则\n- 普通无日期旧行\n";
        let picked = select_memories(&[layer("project", text)], "完全无关的提问", 4_000);
        assert_eq!(picked[0].text, "最近的规则");
    }

    #[test]
    fn selection_respects_the_character_cap() {
        let text = format!("- 2026-12-20：{}\n", "长".repeat(500));
        let picked = select_memories(&[layer("project", &text)], "长", 200);
        let rendered = render_memories(&picked);
        assert!(rendered.chars().count() <= 200, "{}", rendered.chars().count());
    }

    #[test]
    fn append_skips_exact_duplicates() {
        let root = temp_dir("dedupe");
        append(Some(&root), "发布前先跑 npm run build", "project").unwrap();
        append(Some(&root), "  发布前先跑   npm run build ", "project").unwrap();
        let body = std::fs::read_to_string(root.join(".ai-workbench/memory.md")).unwrap();
        assert_eq!(body.lines().count(), 1, "{body}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
