use std::collections::HashSet;

const NOTICE_CHARS: usize = 2_200;
// The existing WeCom and DingTalk transports enforce this UTF-8 byte limit.
const NOTICE_BYTES: usize = 4_096;
const MAX_ITEMS: usize = 10;
pub(crate) const FEATURE_HEADING: &str = "群通知功能清单";

fn notice_header(workspace: &str, kind: &str, start: Option<&str>, end: Option<&str>) -> String {
    let title = match kind {
        "backfill" => "历史功能补充",
        "baseline" => "全量文档已更新",
        _ => "业务文档已更新",
    };
    let workspace = plain_text(workspace).replace(['\n', '\r'], " ");
    let workspace = if workspace.is_empty() {
        "逆向工程"
    } else {
        &workspace
    };
    let mut notice = format!("## {} · {title}", shorten(workspace, 80));
    match (
        start.filter(|date| iso_date(date)),
        end.filter(|date| iso_date(date)),
    ) {
        (Some(from), Some(to)) if from != to => {
            notice.push_str(&format!("\n\n范围：{from} 至 {to}"))
        }
        (Some(date), _) | (_, Some(date)) => notice.push_str(&format!("\n\n日期：{date}")),
        _ => {}
    }

    notice
}

fn business_heading(kind: &str) -> &'static str {
    match kind {
        "baseline" => "项目已有功能",
        "backfill" => "历史功能与规则变化",
        _ => "本次功能与规则变化",
    }
}

/// Only the final writer response is addressed to readers. Research notes can contain
/// internal identifiers and tentative conclusions even after a successful review.
pub(crate) fn business_notice(
    workspace: &str,
    kind: &str,
    start: Option<&str>,
    end: Option<&str>,
    summary: &str,
    file_count: usize,
    quality: &str,
    maintenance_only: bool,
    local_only: bool,
) -> String {
    let mut notice = notice_header(workspace, kind, start, end);
    let quality = quality_note(quality);
    notice.push_str(&format!("\n\n本次更新 {file_count} 份文档。"));
    if local_only {
        notice.push_str("生成结果仅保留在本地，未自动提交或推送。");
    }
    let parsed = parse_notice_items(summary, kind);
    if parsed.features.is_empty() && parsed.explicit_none && parsed.fallback.is_empty() {
        if maintenance_only {
            notice.push_str("\n\n本次仅涉及维护，未发现业务变化。");
        } else {
            notice.push_str("\n\n本次未发现新的功能或规则变化。");
        }
    } else {
        let items = if parsed.features.is_empty() {
            &parsed.fallback
        } else {
            &parsed.features
        };
        if append_section(
            &mut notice,
            business_heading(kind),
            items,
            MAX_ITEMS,
            quality,
        ) == 0
        {
            notice.push_str("\n\n本次更新的具体内容请查看项目文档。");
        }
    }
    notice.push_str(quality);
    notice
}

/// True when the final summary has deliverable business items, or when the
/// checklist did not explicitly confirm that nothing changed.
pub(crate) fn has_notice_items(summary: &str, kind: &str) -> bool {
    let parsed = parse_notice_items(summary, kind);
    if !parsed.features.is_empty() || !parsed.fallback.is_empty() {
        return true;
    }
    !parsed.explicit_none
}

struct NoticeItems {
    features: Vec<String>,
    fallback: Vec<String>,
    explicit_none: bool,
}

fn parse_notice_items(summary: &str, kind: &str) -> NoticeItems {
    let mut section = "";
    let mut features = Vec::new();
    let mut fallback = Vec::new();
    let mut explicit_none = false;
    for line in summary.lines().map(str::trim) {
        if let Some(heading) = heading_title(line) {
            section = heading;
            continue;
        }
        let item = list_item(line).unwrap_or(line).trim_matches('*').trim();
        let (items, text) = match section {
            FEATURE_HEADING => {
                if checklist_none(item) {
                    explicit_none = true;
                    continue;
                }
                let Some(text) = business_feature(item, kind == "baseline") else {
                    continue;
                };
                (&mut features, text)
            }
            "业务更新" | "业务摘要" | "功能点" | "功能清单" => {
                let text = plain_text(item);
                if !business_change(&text)
                    || document_update(item, &text)
                    || leading_document_operation(item).is_some()
                    || item.contains(['｜', '|'])
                {
                    continue;
                }
                (&mut fallback, text)
            }
            _ => continue,
        };
        if items.len() < MAX_ITEMS
            && reader_facing(&text)
            && !items
                .iter()
                .any(|saved: &String| dedupe_key(saved) == dedupe_key(&text))
        {
            items.push(text);
        }
    }
    NoticeItems {
        features,
        fallback,
        explicit_none,
    }
}

fn checklist_none(item: &str) -> bool {
    let text = item.trim().trim_matches('*').trim();
    if text.trim_end_matches(['。', '.']) == "无" {
        return true;
    }
    let Some(rest) = text.strip_prefix('无') else {
        return false;
    };
    rest.starts_with(['。', '.', '（', '(', '：', ':'])
}

fn reader_facing(text: &str) -> bool {
    static INTERNAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?:^|[^A-Za-z])[a-z]+[A-Z][a-z]|[A-Za-z0-9]_[A-Za-z0-9]|[a-z]+\.[a-z]+|",
            r"POM|源码|待核实|补证|采集点|依赖升级|仓库提交|研究记录|模型调用|工作树|提交哈希|固定提交"
        )).unwrap()
    });
    !text.is_empty() && !INTERNAL.is_match(text)
}

/// Historical batch jobs can have several independent summaries and partial coverage.
pub(crate) fn compose(
    workspace: &str,
    kind: &str,
    start: Option<&str>,
    end: Option<&str>,
    summaries: &[String],
    changed_files: &[String],
    quality: &str,
    uncovered: &[String],
) -> String {
    let mut notice = notice_header(workspace, kind, start, end);
    let (business, mut docs) = summary_items(summaries, kind == "baseline");
    let fallback = business.is_empty() && docs.is_empty();
    if fallback {
        docs = document_titles(changed_files);
    }
    let quality = quality_note(quality);
    if !changed_files.is_empty() {
        notice.push_str(&format!("\n\n本次更新 {} 份文档", changed_files.len()));
        if business.is_empty() {
            let status = if !uncovered.is_empty() {
                "，部分来源尚未覆盖"
            } else if kind == "baseline" {
                "，暂未提取到可确认的功能条目"
            } else {
                "，未识别到功能或规则变化"
            };
            notice.push_str(status);
        }
        notice.push('。');
    } else if business.is_empty() && docs.is_empty() && uncovered.is_empty() {
        notice.push_str("\n\n本次没有文档变更。");
    } else if business.is_empty() && docs.is_empty() && !uncovered.is_empty() {
        notice.push_str("\n\n部分来源尚未覆盖，未能确认是否有功能或规则变化。");
    }

    let business_count = append_section(
        &mut notice,
        business_heading(kind),
        &business,
        MAX_ITEMS,
        quality,
    );
    let docs_heading = if fallback {
        "本次更新的文档"
    } else {
        "文档补充与维护说明"
    };
    let docs_limit = if business_count == 0 {
        MAX_ITEMS
    } else {
        (MAX_ITEMS - business_count).min(3)
    };
    let docs_count = append_section(&mut notice, docs_heading, &docs, docs_limit, quality);
    let uncovered_limit = (MAX_ITEMS.saturating_sub(business_count + docs_count)).max(3);
    append_section(
        &mut notice,
        "未覆盖来源",
        uncovered,
        uncovered_limit,
        quality,
    );
    notice.push_str(quality);
    notice
}

/// Sources with commits or changed files that the engine coverage section never
/// positively named (mentions with 未读/跳过/未覆盖 still count as uncovered).
pub(crate) fn uncovered_sources(
    sources: &[crate::reverse_doc_model::SceneSource],
    summaries: &[String],
) -> Vec<String> {
    let coverage = coverage_section_text(summaries);
    let mut items = Vec::new();
    let mut total = 0usize;
    for source in sources {
        let has_work = !source.commits.is_empty()
            || !source.change_files.is_empty()
            || source
                .base
                .as_ref()
                .is_some_and(|base| !base.is_empty() && base != &source.sha);
        if !has_work {
            continue;
        }
        if positively_covered(&coverage, source) {
            continue;
        }
        total += 1;
        let leaf = crate::reverse_doc_domain::source_leaf(&source.path);
        let subject = preferred_commit_subject(&source.commit_subjects);
        let item = if subject.is_empty() {
            format!(
                "{leaf}（{} 个变更文件，{} 个提交）",
                source.change_files.len(),
                source.commits.len()
            )
        } else {
            format!("{leaf} · {subject}")
        };
        items.push(item);
    }
    if total > MAX_ITEMS {
        let keep = MAX_ITEMS.saturating_sub(1);
        items.truncate(keep);
        items.push(format!("另有 {} 仓未列出", total - keep));
    }
    items
}

fn coverage_section_text(summaries: &[String]) -> String {
    let mut out = String::new();
    for summary in summaries {
        let mut in_coverage = false;
        for line in summary.lines() {
            let trimmed = line.trim();
            if let Some(heading) = heading_title(trimmed) {
                in_coverage = heading == "覆盖";
                continue;
            }
            if in_coverage {
                out.push_str(trimmed);
                out.push('\n');
            }
        }
    }
    out
}

fn positively_covered(coverage: &str, source: &crate::reverse_doc_model::SceneSource) -> bool {
    let leaf = crate::reverse_doc_domain::source_leaf(&source.path);
    let basename = source
        .path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty());
    let mut mentioned = false;
    for line in coverage.lines() {
        let hit = (!leaf.is_empty() && line.contains(leaf))
            || line.contains(&source.path)
            || basename.is_some_and(|name| line.contains(name));
        if !hit {
            continue;
        }
        mentioned = true;
        if coverage_negated(line) {
            return false;
        }
    }
    mentioned
}

fn coverage_negated(line: &str) -> bool {
    ["未读", "未核实", "跳过", "未覆盖"]
        .iter()
        .any(|token| line.contains(token))
}

fn preferred_commit_subject(subjects: &[String]) -> &str {
    let preferred = subjects.iter().map(|line| line.trim()).find(|line| {
        if line.is_empty() {
            return false;
        }
        let lower = line.to_ascii_lowercase();
        lower.starts_with("feat")
            || lower.starts_with("fix")
            || line.contains("功能")
            || line.contains("新增")
    });
    preferred
        .or_else(|| {
            subjects
                .iter()
                .map(|line| line.trim())
                .find(|line| !line.is_empty())
        })
        .unwrap_or("")
}

fn business_feature(item: &str, baseline: bool) -> Option<String> {
    let mut fields = item
        .split(['｜', '|'])
        .map(|field| plain_text(field.trim()));
    let (kind, name, change, impact) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let allowed = if baseline {
        kind == "已有"
    } else {
        matches!(
            kind.as_str(),
            "新增" | "优化" | "规则调整" | "修复" | "下线"
        )
    };
    if !allowed
        || name.is_empty()
        || change.is_empty()
        || impact.is_empty()
        || fields.next().is_some()
    {
        return None;
    }
    let pause = if change.ends_with(['。', '！', '？', '.', '!', '?']) {
        ""
    } else {
        "。"
    };
    Some(format!("【{kind}】{name} · {change}{pause}{impact}"))
}

fn heading_title(line: &str) -> Option<&str> {
    let heading = line
        .strip_prefix("### ")
        .or_else(|| line.strip_prefix("## "))?;
    Some(heading.trim().trim_end_matches([':', '：']).trim())
}

/// `##` always switches section. `###` only enters the feature checklist when
/// structured mode already saw that heading; other `###` subheads stay put so
/// coverage's `### 功能点` does not become a feature section.
fn apply_summary_heading<'a>(line: &'a str, structured: bool, section: &mut &'a str) -> bool {
    let is_h3 = line.starts_with("### ");
    let is_h2 = line.starts_with("## ");
    if !is_h2 && !is_h3 {
        return false;
    }
    let Some(heading) = heading_title(line) else {
        return true;
    };
    if is_h3 {
        if structured && heading == FEATURE_HEADING {
            *section = FEATURE_HEADING;
        }
        return true;
    }
    *section = heading;
    true
}

fn summary_items(summaries: &[String], baseline: bool) -> (Vec<String>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut business = Vec::new();
    let mut docs = Vec::new();
    for summary in summaries {
        let structured = summary.lines().any(|line| {
            heading_title(line.trim()).is_some_and(|heading| heading == FEATURE_HEADING)
        });
        let mut section = "";
        for line in summary.lines().map(str::trim) {
            if apply_summary_heading(line, structured, &mut section) {
                continue;
            }
            let Some(item) = list_item(line) else {
                continue;
            };
            if section == FEATURE_HEADING {
                if let Some(feature) = business_feature(item, baseline) {
                    if business.len() < MAX_ITEMS && seen.insert(dedupe_key(&feature)) {
                        business.push(feature);
                    }
                }
                continue;
            }
            let relevant = if structured {
                section == "功能点"
            } else {
                matches!(section, "业务更新" | "功能点" | "业务摘要" | "功能清单")
            };
            if !relevant || process_line(item) {
                continue;
            }
            let operation = leading_document_operation(item);
            let cleaned = match operation {
                Some((verb, rest)) => plain_text(&format!("{verb}文档{rest}")),
                None => plain_text(item),
            };
            let is_business = !structured
                && operation.is_none()
                && !document_update(item, &cleaned)
                && business_change(&cleaned);
            let target = if is_business {
                &mut business
            } else {
                &mut docs
            };
            if target.len() < MAX_ITEMS && !cleaned.is_empty() && seen.insert(dedupe_key(&cleaned))
            {
                target.push(cleaned);
            }
        }
        if business.len() >= MAX_ITEMS && docs.len() >= MAX_ITEMS {
            break;
        }
    }
    (business, docs)
}

fn iso_date(value: &str) -> bool {
    value.len() == 10
        && value.bytes().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

fn quality_note(quality: &str) -> &'static str {
    if quality.trim().is_empty() {
        return "";
    }
    if quality == crate::reverse_doc_model::QUALITY_SKIPPED {
        "\n\n质量检查：已跳过（项目未开启）"
    } else if quality == "已通过质检" {
        "\n\n质量检查：已通过"
    } else if crate::reverse_doc_model::quality_blocks(quality) {
        "\n\n质量检查：未通过"
    } else if crate::reverse_doc_model::quality_passed(quality) {
        "\n\n质量检查：已通过"
    } else {
        "\n\n质量检查：未完成"
    }
}

fn list_item(line: &str) -> Option<&str> {
    if let Some(item) = line.strip_prefix(['-', '*', '·', '•', '+']) {
        return Some(item.trim_start());
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    line[digits..]
        .strip_prefix(['.', '、', '）', ')', '．'])
        .map(str::trim_start)
}

fn process_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "模型调用",
        "模型服务",
        "上游模型",
        "模型输出",
        "进程",
        "落盘",
        "工作树",
        "扫描源码",
        "读取证据",
        "固定提交",
        "提交哈希",
        "代码路径",
        "第几批",
        "本批",
        "批次",
        "单测",
        "git 日志",
        "webhook",
        "dsh ",
        "tianji",
        "token",
        "provider",
        "worktree",
        "subagent",
    ]
    .iter()
    .any(|part| lower.contains(part))
}

fn document_update(raw: &str, cleaned: &str) -> bool {
    let subject = cleaned
        .split(['，', '。', ':', '：', '；', ';'])
        .next()
        .unwrap_or(cleaned);
    let maintenance = [
        "文档", "说明", "明确", "记录", "补充", "梳理", "归纳", "整理", "修订", "核对",
    ];
    if maintenance
        .iter()
        .any(|word| subject.starts_with(word) || subject.ends_with(word))
    {
        return true;
    }
    raw.split_once([':', '：']).is_some_and(|(_, rest)| {
        maintenance
            .iter()
            .any(|word| rest.trim_start().starts_with(word))
    })
}

fn leading_document_operation(raw: &str) -> Option<(&str, &str)> {
    let boundary = raw.find(['，', '。', '；', ';', ',']).unwrap_or(raw.len());
    let (clause, reason) = raw.split_at(boundary);
    ["新增", "创建", "更新", "维护", "修订"]
        .into_iter()
        .find_map(|verb| {
            let object = clause.strip_prefix(verb)?.trim();
            let path = object.trim_matches('`').to_ascii_lowercase();
            if (path.ends_with(".md") || path.ends_with(".markdown"))
                && (object.starts_with('`') || path.contains(['/', '\\']))
            {
                Some((verb, reason))
            } else {
                None
            }
        })
}

fn business_change(line: &str) -> bool {
    [
        "新增",
        "增加",
        "支持",
        "允许",
        "可按",
        "可以",
        "调整",
        "变更",
        "优化",
        "不再",
        "改为",
        "限制",
        "规则由",
        "仅限",
        "移除",
        "下线",
        "迁移",
        "修复",
    ]
    .iter()
    .any(|word| line.contains(word))
}

fn dedupe_key(value: &str) -> String {
    value
        .trim_end_matches(['。', '！', '？', '；', '.', '!', '?', ';'])
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn document_titles(files: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    files
        .iter()
        .filter_map(|file| {
            let name = file.rsplit(['/', '\\']).next()?;
            let (name, extension) = name.rsplit_once('.')?;
            if !extension.eq_ignore_ascii_case("md") && !extension.eq_ignore_ascii_case("markdown")
            {
                return None;
            }
            let name = name.trim_start_matches(|c: char| {
                c.is_ascii_digit() || matches!(c, ' ' | '-' | '_' | '.')
            });
            let title = plain_text(&name.replace(['_', '-'], " "));
            if title.is_empty() || !seen.insert(dedupe_key(&title)) {
                None
            } else {
                Some(title)
            }
        })
        .take(MAX_ITEMS)
        .collect()
}

fn append_section(
    out: &mut String,
    heading: &str,
    items: &[String],
    limit: usize,
    suffix: &str,
) -> usize {
    let mut count = 0;
    for item in items.iter().take(limit) {
        let heading = if count == 0 {
            format!("\n\n**{heading}**")
        } else {
            String::new()
        };
        let line = format!("{heading}\n- {item}");
        if out.len() + line.len() + suffix.len() > NOTICE_BYTES
            || out.chars().count() + line.chars().count() + suffix.chars().count() > NOTICE_CHARS
        {
            continue;
        }
        out.push_str(&line);
        count += 1;
    }
    count
}

fn shorten(value: &str, limit: usize) -> String {
    match value.char_indices().nth(limit - 1) {
        Some((index, next)) if value.len() > index + next.len_utf8() => {
            format!("{}…", value[..index].trim_end())
        }
        _ => value.to_string(),
    }
}

fn plain_text(value: &str) -> String {
    let value = without_markup(value);
    let mut text = String::new();
    for piece in value.split_inclusive(is_boundary) {
        let (word, separator) = match piece.char_indices().next_back() {
            Some((index, last)) if is_boundary(last) => (&piece[..index], &piece[index..]),
            _ => (piece, ""),
        };
        if !technical_token(word) {
            text.push_str(word);
        }
        text.push_str(separator);
    }
    let mut result = String::new();
    for part in text.split_whitespace() {
        if !result.is_empty()
            && !part.starts_with(['，', '。', '；', '：', '、', ')', '）', ',', '.'])
        {
            result.push(' ');
        }
        result.push_str(part);
    }
    let result = result
        .replace("（，）", "")
        .replace("（）", "")
        .replace("(,)", "")
        .replace("()", "");
    result
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | '，' | '；' | ';' | '、' | '→')
        })
        .trim()
        .to_owned()
}

fn is_boundary(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '，' | '。'
                | '：'
                | '；'
                | '、'
                | '！'
                | '？'
                | '（'
                | '）'
                | '【'
                | '】'
                | '“'
                | '”'
                | '《'
                | '》'
                | ','
                | ';'
                | '('
                | ')'
                | '['
                | ']'
                | '!'
                | '"'
                | '\''
                | '→'
                | '·'
                | '—'
        )
}

fn technical_token(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let lower = word.trim_end_matches('.').to_ascii_lowercase();
    lower.contains(['/', '\\', '@'])
        || lower.contains(".md#")
        || [
            ".md",
            ".markdown",
            ".rs",
            ".java",
            ".kt",
            ".js",
            ".ts",
            ".tsx",
            ".jsx",
            ".py",
            ".json",
            ".toml",
            ".yaml",
            ".yml",
            ".xml",
            ".sql",
            ".sh",
            ".go",
            ".cs",
            ".cpp",
            ".html",
            ".css",
            ".log",
        ]
        .iter()
        .any(|extension| lower.ends_with(extension))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|piece| {
                (7..=64).contains(&piece.len())
                    && piece.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}

fn without_markup(mut value: &str) -> String {
    let mut out = String::new();
    while let Some(start) = value.find(['`', '[', '<', '*', '#']) {
        out.push_str(&value[..start]);
        let marker = value.as_bytes()[start];
        value = &value[start + 1..];
        match marker {
            b'`' => {
                value = value
                    .split_once('`')
                    .map(|(_, rest)| rest)
                    .unwrap_or_default();
            }
            b'<' => {
                value = value
                    .split_once('>')
                    .map(|(_, rest)| rest)
                    .unwrap_or_default();
            }
            b'[' => {
                if let Some((label, rest)) = markdown_link(value) {
                    out.push_str(&without_markup(label));
                    value = rest;
                }
            }
            _ => {}
        }
    }
    out.push_str(value);
    out.replace(']', "")
}

fn markdown_link(value: &str) -> Option<(&str, &str)> {
    let (label, target) = value.split_once(']')?;
    let target = target.strip_prefix('(')?;
    let mut level = 1;
    let mut escaped = false;
    for (index, c) in target.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '(' => level += 1,
            ')' => {
                level -= 1;
                if level == 0 {
                    return Some((label, &target[index + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_none_checklist_with_explanation_does_not_drop_to_generic_fallback() {
        let summary = "## 本轮成果\n- 仅换锚与批次登记\n## 群通知功能清单\n无。（本批源码仓固定提交零前移，无任何可确认的功能、流程或规则变化。）";
        let notice = business_notice(
            "prod",
            "incremental",
            Some("2026-12-19"),
            Some("2026-12-19"),
            summary,
            8,
            "已跳过独立质检",
            true,
            false,
        );
        assert!(
            !notice.contains("本次更新的具体内容请查看项目文档。"),
            "{notice}"
        );
        assert!(
            notice.contains("本次仅涉及维护，未发现业务变化。"),
            "{notice}"
        );
        assert!(!notice.contains("零前移"), "{notice}");
        let explained = business_notice(
            "prod",
            "incremental",
            Some("2026-12-19"),
            Some("2026-12-19"),
            summary,
            8,
            "已跳过独立质检",
            false,
            false,
        );
        assert!(
            explained.contains("本次未发现新的功能或规则变化。"),
            "{explained}"
        );
        assert!(
            !explained.contains("本次更新的具体内容请查看项目文档。"),
            "{explained}"
        );
        assert!(!has_notice_items(summary, "incremental"));
    }

    #[test]
    fn notice_items_follow_checklist_and_keep_missing_lists_deliverable() {
        let none = "## 群通知功能清单\n无。（本批源码仓固定提交零前移，无任何可确认的功能、流程或规则变化。）";
        assert!(!has_notice_items(none, "incremental"));
        let items =
            "## 群通知功能清单\n- 修复｜商品导入｜按批次统计失败数｜运营可核对 Excel 导入结果";
        assert!(has_notice_items(items, "incremental"));
        let missing = "## 本轮成果\n- 仅换锚与批次登记";
        assert!(has_notice_items(missing, "incremental"));
        let fallback = "## 业务摘要\n- 支持按日期查询报价\n## 群通知功能清单\n无";
        assert!(has_notice_items(fallback, "incremental"));
    }

    #[test]
    fn scene_checklist_skips_incomplete_items_and_preserves_business_terms() {
        let summary = "## 业务摘要\n- 支持旧摘要\n### 群通知功能清单\n\
            - 新增｜报价｜缺少业务影响\n\
            - 修复｜商品导入｜按批次统计失败数｜运营可核对 Excel 导入结果\n\
            - 修复 | 商品导入 | 按批次统计失败数 | 运营可核对 Excel 导入结果。\n\
            - 规则调整｜积分｜调整为1.2倍｜会员可获得额外积分\n\
            - 规则调整｜积分｜调整为12倍｜会员可获得额外积分\n\
            - 已有｜历史功能｜提供查询｜采购可查看\n\
            ## 研究记录\n- 修复｜内部说明｜技术细节｜仅供核实";
        let notice = business_notice(
            "prod",
            "incremental",
            None,
            None,
            summary,
            3,
            "",
            false,
            false,
        );
        assert_eq!(notice.matches("【修复】商品导入").count(), 1, "{notice}");
        assert_eq!(notice.matches("【规则调整】积分").count(), 2);
        assert!(!notice.contains("旧摘要") && !notice.contains("内部说明"));
        assert!(!notice.contains("历史功能") && !notice.contains("缺少业务影响"));
        let baseline =
            business_notice("prod", "baseline", None, None, summary, 3, "", false, false);
        assert!(baseline.contains("【已有】历史功能") && !baseline.contains("【修复】"));
    }

    #[test]
    fn business_notice_only_delivers_whole_items_within_transport_limits() {
        let summary = format!(
            "## 群通知功能清单\n- 新增｜过长｜{}｜尾部\n{}",
            "甲".repeat(1600),
            (0..15)
                .map(|n| format!("- 新增｜方案{n}｜{}｜完整结尾", "乙".repeat(175)))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let body = business_notice(
            "prod",
            "backfill",
            None,
            None,
            &summary,
            16,
            "未发现过时或矛盾",
            false,
            true,
        );
        assert!(body.len() <= NOTICE_BYTES && body.chars().count() <= NOTICE_CHARS);
        assert!(body.contains("仅保留在本地，未自动提交或推送"));
        assert!(!body.contains("过长") && !body.contains('…'));
        assert!((1..=MAX_ITEMS).contains(&body.matches("【新增】").count()));
        assert!(body
            .lines()
            .filter(|line| line.starts_with("- "))
            .all(|line| line.ends_with("完整结尾")));
        assert!(body.ends_with("质量检查：已通过"));
    }

    #[test]
    fn baseline_lists_existing_capabilities_before_document_titles() {
        let summary = "## 功能点\n- 工程文档导航\n- 天玑与模型服务\n## 群通知功能清单\n- 已有｜任务恢复｜中断后可从最近的检查点继续任务｜适合分多步完成的长任务\n- 已有｜文档更新｜可从上次采集点更新受影响的文档｜维护者可以持续补齐文档\n- 新增｜消息导出｜导出群聊消息｜供运营复盘\n## 代码引用\n- src/internal.rs";
        let notice = compose(
            "工作台",
            "baseline",
            None,
            None,
            &[summary.into()],
            &[],
            "",
            &[],
        );
        let (features, docs) = notice.split_once("**文档补充与维护说明**").unwrap();
        assert!(features.contains("**项目已有功能**"), "{notice}");
        assert!(
            features.contains(
                "【已有】任务恢复 · 中断后可从最近的检查点继续任务。适合分多步完成的长任务"
            ),
            "{notice}"
        );
        assert!(
            features.contains(
                "【已有】文档更新 · 可从上次采集点更新受影响的文档。维护者可以持续补齐文档"
            ),
            "{notice}"
        );
        assert!(
            docs.contains("工程文档导航") && !notice.contains("消息导出"),
            "{notice}"
        );
    }

    #[test]
    fn incremental_lists_actual_changes_and_reports_when_only_docs_changed() {
        let summary = "## 群通知功能清单\n- 新增 | 发票导出 | 可按月份导出电子发票 | 财务月末对账\n- 优化｜商机去重｜关闭后保留已选的重复间隔。｜坐席再次开启时无需重复设置。\n- 新增｜模糊描述｜进行了优化｜\n- 已有｜账号登录｜已有登录入口｜员工登录\n## 功能点\n- 补充导出说明";
        let notice = compose(
            "业务",
            "incremental",
            None,
            None,
            &[summary.into()],
            &[],
            "",
            &[],
        );
        assert!(notice.contains("**本次功能与规则变化**"), "{notice}");
        assert!(
            notice.contains("【新增】发票导出 · 可按月份导出电子发票。财务月末对账"),
            "{notice}"
        );
        assert!(
            notice.contains(
                "【优化】商机去重 · 关闭后保留已选的重复间隔。坐席再次开启时无需重复设置。"
            ),
            "{notice}"
        );
        assert!(
            !notice.contains("账号登录") && !notice.contains("模糊描述"),
            "{notice}"
        );

        let notice = compose(
            "业务",
            "incremental",
            None,
            None,
            &["## 群通知功能清单\n无\n## 功能点\n- 新增业务文档导航".into()],
            &["docs/README.md".into()],
            "",
            &[],
        );
        assert!(
            notice.contains("本次更新 1 份文档，未识别到功能或规则变化。"),
            "{notice}"
        );
        assert!(!notice.contains("**本次功能与规则变化**"), "{notice}");

        let uncovered = ["orders-service · feat: 上线发票导出".into()];
        let notice = compose(
            "业务",
            "incremental",
            None,
            None,
            &["## 群通知功能清单\n无\n## 功能点\n- 补充父 POM 版本基线".into()],
            &["docs/README.md".into()],
            "",
            &uncovered,
        );
        assert!(
            notice.contains("本次更新 1 份文档，部分来源尚未覆盖。"),
            "{notice}"
        );
        assert!(!notice.contains("未识别到功能或规则变化"), "{notice}");
        assert!(
            notice.contains("**未覆盖来源**") && notice.contains("orders-service"),
            "{notice}"
        );
    }

    #[test]
    fn backfill_uses_verified_business_sections_and_redacts_technical_details() {
        let summaries = [
            "先读取提交与日志。\n## 业务更新\n- 发票导出：财务人员可以按月份导出电子发票，见 [开票说明](D:/temp/finance%20docs/billing.md)。\n- 新增 `doc/01_订单状态.md`，补充说明取消后的退款状态。\n- 调整积分兑换规则（`src/main/Rules.java@1459acf1:L2-L8`，abcdef987643）\n- 本批模型调用成功，生成摘要。\n## 代码引用\n- 忽略这一行和 src/main/Rules.java\n## 覆盖\n- 忽略覆盖证据"
                .into(),
            "## 功能点\n1. 发票导出：财务人员可以按月份导出电子发票，见 [开票说明](doc/billing.md)。\n2. 调整 积分兑换规则（`src/main/other.rs`，abcdef987643）\n3. 补充说明优惠券到期后如何恢复"
                .into(),
        ];
        let result = compose(
            "prod",
            "backfill",
            Some("2026-11-01"),
            Some("2026-11-05"),
            &summaries,
            &[],
            "未发现过时或矛盾\n- [建议] 看 `D:/temp/trace.log`",
            &[],
        );
        assert!(result.starts_with("## prod · 历史功能补充"), "{result}");
        assert!(result.contains("2026-11-01 至 2026-11-05"), "{result}");
        let (business, docs) = result.split_once("**文档补充与维护说明**").unwrap();
        assert!(business.contains("**历史功能与规则变化**"), "{result}");
        assert_eq!(business.matches("发票导出").count(), 1, "{result}");
        assert_eq!(business.matches("积分兑换规则").count(), 1, "{result}");
        assert!(business.contains("开票说明"), "{result}");
        assert!(
            docs.contains("退款状态") && docs.contains("优惠券到期"),
            "{result}"
        );
        assert!(
            docs.contains("新增文档，补充说明取消后的退款状态。"),
            "{result}"
        );
        assert!(result.contains("质量检查：已通过"), "{result}");
        for absent in [
            "D:/",
            ".md",
            ".java",
            "1459acf1",
            "abcdef987643",
            "代码引用",
            "覆盖证据",
            "模型调用",
            "上线",
        ] {
            assert!(!result.contains(absent), "leaked {absent}: {result}");
        }
    }

    #[test]
    fn old_run_falls_back_to_document_titles_without_inventing_features() {
        let files = [
            "D:\\products\\project\\doc\\orders\\03_订单状态.md".into(),
            "doc/01_退款规则.md".into(),
            "doc/copy/03_订单状态.md".into(),
            "src/rules.rs".into(),
        ];
        let result = compose(
            "prod",
            "baseline",
            None,
            None,
            &["一直在读取历史。\n## 覆盖\n- 新增并开放退款功能".into()],
            &files,
            "质检执行超时，参考 C:/internal/model.log",
            &[],
        );
        assert!(result.starts_with("## prod · 全量文档已更新"), "{result}");
        assert!(result.contains("本次更新的文档"), "{result}");
        assert_eq!(result.matches("订单状态").count(), 1, "{result}");
        assert!(result.contains("退款规则"), "{result}");
        assert!(result.contains("质量检查：未完成"), "{result}");
        for absent in [
            "功能与规则变化",
            "开放退款",
            "src/",
            "orders",
            ".md",
            "C:/",
            "已通过",
        ] {
            assert!(!result.contains(absent), "leaked {absent}: {result}");
        }
    }

    #[test]
    fn keeps_human_link_label_and_ignores_technical_subheadings() {
        let summaries = [
            "## 功能点\n- 新增到店退款，见 [门店处理流程](doc/pos(old)/refund.md)。\n## 覆盖\n### 功能点\n- 新增文档之外的能力"
                .into(),
        ];
        let result = compose("门店", "incremental", None, None, &summaries, &[], "", &[]);
        assert!(result.contains("见 门店处理流程。"), "{result}");
        assert!(
            !result.contains("refund.md") && !result.contains("之外的能力"),
            "{result}"
        );
    }

    #[test]
    fn unquoted_document_path_has_a_readable_replacement() {
        let summaries = [
            "## 功能点\n- 新增doc/path.md，记录接待规则。\n- 创建 D:\\repo\\doc\\路径说明.md；明确导出限制。"
                .into(),
        ];
        let result = compose("门店", "incremental", None, None, &summaries, &[], "", &[]);
        assert!(result.contains("新增文档，记录接待规则。"), "{result}");
        assert!(result.contains("创建文档；明确导出限制。"), "{result}");
        assert!(
            !result.contains("路径说明") && !result.contains("D:"),
            "{result}"
        );
    }

    #[test]
    fn deduplication_preserves_distinct_numeric_rules() {
        let summaries =
            ["## 功能点\n- 调整积分享受 1.2 倍倍率。\n- 调整积分享受 12 倍倍率。".into()];
        let result = compose("积分", "incremental", None, None, &summaries, &[], "", &[]);
        assert!(
            result.contains("1.2 倍") && result.contains("12 倍"),
            "{result}"
        );
    }

    #[test]
    fn uncovered_sources_lists_unread_repos_with_subjects() {
        use crate::reverse_doc_model::SceneSource;
        let sources = vec![
            SceneSource {
                path: r"D:\prod\orders-service".into(),
                branch: "main".into(),
                sha: "aaa".into(),
                base: Some("bbb".into()),
                change_files: vec!["src/Invoice.java".into()],
                commits: vec!["aaa".into()],
                commit_subjects: vec!["chore: prep".into(), "feat: 上线发票导出".into()],
                change_kind: "code".into(),
            },
            SceneSource {
                path: r"D:\prod\parent-pom".into(),
                branch: "main".into(),
                sha: "ccc".into(),
                base: Some("ddd".into()),
                change_files: vec!["pom.xml".into()],
                commits: vec!["ccc".into()],
                commit_subjects: vec!["chore: bump parent".into()],
                change_kind: "build".into(),
            },
        ];
        let summaries = ["## 群通知功能清单\n无\n## 功能点\n- 补充 parent-pom 版本基线\n## 覆盖\n- parent-pom 已维护".into()];
        let uncovered = uncovered_sources(&sources, &summaries);
        assert_eq!(uncovered.len(), 1, "{uncovered:?}");
        assert!(uncovered[0].contains("orders-service"), "{uncovered:?}");
        assert!(uncovered[0].contains("发票导出"), "{uncovered:?}");
    }

    #[test]
    fn coverage_unread_or_skipped_mentions_remain_uncovered() {
        use crate::reverse_doc_model::SceneSource;
        let sources = vec![SceneSource {
            path: r"D:\prod\orders-service".into(),
            branch: "main".into(),
            sha: "aaa".into(),
            base: Some("bbb".into()),
            change_files: vec!["src/A.java".into()],
            commits: vec!["aaa".into()],
            commit_subjects: vec!["feat: 上线".into()],
            change_kind: "code".into(),
        }];
        let summaries =
            ["## 功能点\n- 说明\n## 覆盖\n- 13 仓增量未读 · orders-service\n- billing 跳过：无业务变更".into()];
        let uncovered = uncovered_sources(&sources, &summaries);
        assert_eq!(uncovered.len(), 1, "{uncovered:?}");
        assert!(uncovered[0].contains("orders-service"), "{uncovered:?}");
    }

    #[test]
    fn uncovered_sources_reports_remaining_count_beyond_cap() {
        use crate::reverse_doc_model::SceneSource;
        let sources: Vec<_> = (0..12)
            .map(|i| SceneSource {
                path: format!(r"D:\prod\svc-{i}"),
                branch: "main".into(),
                sha: format!("sha{i}"),
                base: Some("base".into()),
                change_files: vec!["a.rs".into()],
                commits: vec![format!("sha{i}")],
                commit_subjects: vec![format!("feat: change {i}")],
                change_kind: "code".into(),
            })
            .collect();
        let uncovered = uncovered_sources(&sources, &["## 覆盖\n- 无".into()]);
        assert_eq!(uncovered.len(), MAX_ITEMS, "{uncovered:?}");
        assert!(
            uncovered
                .last()
                .is_some_and(|line| line.contains("另有 3 仓未列出")),
            "{uncovered:?}"
        );
    }

    #[test]
    fn feature_checklist_accepts_h3_heading_only() {
        let h3 = ["### 群通知功能清单\n- 新增｜发票导出｜支持导出｜财务".into()];
        let result = compose("门店", "incremental", None, None, &h3, &[], "", &[]);
        assert!(result.contains("【新增】发票导出"), "{result}");
        let nested = [
            "## 群通知功能清单\n- 新增｜正式条目｜能用｜用户\n## 覆盖\n### 功能点\n- 新增文档之外的能力"
                .into(),
        ];
        let nested_result = compose("门店", "incremental", None, None, &nested, &[], "", &[]);
        assert!(
            nested_result.contains("【新增】正式条目"),
            "{nested_result}"
        );
        assert!(!nested_result.contains("之外的能力"), "{nested_result}");
    }

    #[test]
    fn caps_character_and_byte_counts_and_keeps_verified_quality_status() {
        let bullets = (0..30)
            .map(|i| format!("- 新增方案{i}：{}", "面向不同工单场景的通知规则".repeat(80)))
            .collect::<Vec<_>>()
            .join("\n");
        let result = compose(
            &"客服".repeat(100),
            "incremental",
            None,
            None,
            &[format!("## 功能点\n{bullets}")],
            &[],
            "- [block] `doc/internal.md` → `src/internal.rs@e44acebf:L8`\n未发现过时或矛盾",
            &[],
        );
        assert!(result.chars().count() <= 2_200 && result.len() <= 4_096);
        assert!(result.lines().filter(|line| line.starts_with("- ")).count() <= 10);
        assert!(
            result.contains("质量检查：未通过") && !result.contains("internal"),
            "{result}"
        );
    }
}
