use std::collections::HashSet;

const NOTICE_CHARS: usize = 2_200;
// The existing WeCom and DingTalk transports enforce this UTF-8 byte limit.
const NOTICE_BYTES: usize = 4_096;
const MAX_ITEMS: usize = 10;
const ITEM_CHARS: usize = 150;

pub(crate) fn compose(
    workspace: &str,
    kind: &str,
    start: Option<&str>,
    end: Option<&str>,
    summaries: &[String],
    changed_files: &[String],
    quality: &str,
) -> String {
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

    let (business, mut docs) = summary_items(summaries);
    let fallback = business.is_empty() && docs.is_empty();
    if fallback {
        docs = document_titles(changed_files);
    }
    let quality = quality_note(quality);
    if business.is_empty() && docs.is_empty() {
        if changed_files.is_empty() {
            notice.push_str("\n\n本次没有文档变更。");
        } else {
            notice.push_str(&format!("\n\n本次更新了 {} 份文档。", changed_files.len()));
        }
    } else {
        let business_max = MAX_ITEMS - docs.len().min(4);
        let business_heading = match kind {
            "baseline" => "功能与规则梳理",
            "backfill" => "历史功能与规则变化",
            _ => "本次功能与规则变化",
        };
        let business_count = append_section(
            &mut notice,
            business_heading,
            &business,
            business_max,
            quality,
        );
        let docs_heading = if fallback {
            "本次更新的文档"
        } else {
            "文档补充与维护说明"
        };
        append_section(
            &mut notice,
            docs_heading,
            &docs,
            MAX_ITEMS - business_count,
            quality,
        );
    }
    notice.push_str(quality);
    notice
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
    let mut lines = quality
        .lines()
        .map(|line| line.trim().trim_start_matches(['-', '*']).trim());
    if lines
        .clone()
        .any(|line| line.starts_with("[阻断]") || line.starts_with("[block]"))
    {
        "\n\n质量检查：未通过"
    } else if lines.any(|line| line.starts_with("未发现过时或矛盾")) {
        "\n\n质量检查：已通过"
    } else {
        "\n\n质量检查：未完成"
    }
}

fn summary_items(summaries: &[String]) -> (Vec<String>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut business = Vec::new();
    let mut docs = Vec::new();
    for summary in summaries {
        let mut in_business = false;
        for line in summary.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                in_business = line.strip_prefix("## ").is_some_and(|heading| {
                    matches!(
                        heading.trim().trim_end_matches([':', '：']),
                        "业务更新" | "功能点" | "业务摘要" | "功能清单"
                    )
                });
                continue;
            }
            if !in_business {
                continue;
            }
            let Some(item) = list_item(line) else {
                continue;
            };
            if process_line(item) {
                continue;
            }
            let operation = leading_document_operation(item);
            let cleaned = match operation {
                Some((verb, rest)) => plain_text(&format!("{verb}文档{rest}")),
                None => plain_text(item),
            };
            let is_document = operation.is_some() || document_update(item, &cleaned);
            let item = cleaned;
            if item.is_empty() || !seen.insert(dedupe_key(&item)) {
                continue;
            }
            if !is_document && business_change(&item) {
                if business.len() < MAX_ITEMS {
                    business.push(item);
                }
            } else if docs.len() < MAX_ITEMS {
                docs.push(item);
            }
        }
        if business.len() >= MAX_ITEMS && docs.len() >= MAX_ITEMS {
            break;
        }
    }
    (business, docs)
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
        let line = format!("{heading}\n- {}", shorten(item, ITEM_CHARS));
        if out.len() + line.len() + suffix.len() > NOTICE_BYTES
            || out.chars().count() + line.chars().count() + suffix.chars().count() > NOTICE_CHARS
        {
            break;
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
        let result = compose("门店", "incremental", None, None, &summaries, &[], "");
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
        let result = compose("门店", "incremental", None, None, &summaries, &[], "");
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
        let result = compose("积分", "incremental", None, None, &summaries, &[], "");
        assert!(
            result.contains("1.2 倍") && result.contains("12 倍"),
            "{result}"
        );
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
        );
        assert!(result.chars().count() <= 2_200 && result.len() <= 4_096);
        assert!(result.lines().filter(|line| line.starts_with("- ")).count() <= 10);
        assert!(
            result.contains("质量检查：未通过") && !result.contains("internal"),
            "{result}"
        );
    }
}
