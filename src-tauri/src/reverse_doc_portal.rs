use serde::{Deserialize, Serialize};

const DATA_ANCHOR: &str =
    "document.getElementById('docs-data').textContent = JSON.stringify(DATA);";
const VIEW_ANCHOR: &str = "contentEl.innerHTML = mdRender(changelog.markdown, -1);";
const OPEN: &str = "/* ai-workbench:portal-history:v1 */\nvar workbenchPortalHistory = ";
const CLOSE: &str = ";\n/* ai-workbench:end-portal-history */";
const CURRENT: &str = "DATA.changelog.version = workbenchPortalHistory[0].version;\nDATA.changelog.date = workbenchPortalHistory[0].label;\n";
const VIEW: &str = r#"
    workbenchPortalHistory.slice().reverse().forEach(function (release) {
      var section = document.createElement('section');
      var heading = document.createElement('h2');
      heading.textContent = release.version + ' · ' + release.label;
      var summary = document.createElement('p');
      summary.style.whiteSpace = 'pre-wrap';
      summary.textContent = release.summary;
      section.appendChild(heading); section.appendChild(summary);
      contentEl.insertBefore(section, contentEl.firstChild);
    });"#;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Release {
    version: String,
    label: String,
    summary: String,
}

fn release(markdown: &str, start: usize, end: usize) -> Result<Release, String> {
    if start == 0 || end < start || end - start >= 30 {
        return Err("请选择本版 Markdown 中 1 至 30 行版本摘要".into());
    }
    let lines: Vec<_> = markdown.lines().collect();
    let (heading, title) = lines
        .iter()
        .enumerate()
        .find_map(|(offset, line)| line.strip_prefix("## ").map(|title| (offset, title.trim())))
        .ok_or("版本日志须以二级标题列出最新版本，如 ## v1.2.3 · 日期回填")?;
    let version = title.split_whitespace().next().unwrap_or_default();
    if version.len() > 80
        || !version.strip_prefix('v').is_some_and(|rest| {
            rest.starts_with(|ch: char| ch.is_ascii_digit())
                && rest
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b".-_+".contains(&ch))
        })
    {
        return Err("最新二级标题缺少有效版本号，如 v1.2.3".into());
    }
    let limit = lines
        .iter()
        .enumerate()
        .skip(heading + 1)
        .find(|(_, line)| line.starts_with("## ") || line.starts_with("# "))
        .map_or(lines.len(), |(index, _)| index);
    if start <= heading + 1 || end > limit {
        return Err("摘要行必须位于最新版本标题下，不可跨版本".into());
    }
    let label = title[version.len()..]
        .trim_start_matches(|ch: char| ch.is_whitespace() || "·—-".contains(ch));
    let summary = lines[start - 1..end].join("\n");
    if summary.trim().is_empty()
        || summary.len() > 12_000
        || label.len() > 320
        || summary.contains('\0')
    {
        return Err("请选择非空、简短的版本摘要".into());
    }
    Ok(Release {
        version: version.into(),
        label: if label.is_empty() {
            "文档修订"
        } else {
            label
        }
        .into(),
        summary: summary.trim().into(),
    })
}

pub(super) fn render(
    html: &str,
    markdown: &str,
    start: usize,
    end: usize,
) -> Result<(String, String), String> {
    let release = release(markdown, start, end)?;
    let version = release.version.clone();
    if html.matches(DATA_ANCHOR).count() != 1
        || html.matches(VIEW_ANCHOR).count() != 1
        || html.contains('\0')
    {
        return Err("未识别唯一的离线门户数据与版本日志入口；已保留原 HTML，请人工核对模板".into());
    }
    let (prefix, suffix) = html.split_once(DATA_ANCHOR).unwrap();
    if !suffix.contains(VIEW_ANCHOR) {
        return Err("门户日志入口顺序异常".into());
    }
    let eol = if html
        .split_once('\n')
        .is_some_and(|(line, _)| line.ends_with('\r'))
    {
        "\r\n"
    } else {
        "\n"
    };
    let open = OPEN.replace('\n', eol);
    let tail = format!("{CLOSE}\n{CURRENT}").replace('\n', eol);
    let view = format!("{VIEW_ANCHOR}{VIEW}").replace('\n', eol);
    let managed = prefix.contains(&open);
    let (prefix, mut history): (&str, Vec<Release>) = if managed {
        let (prefix, rest) = prefix.split_once(&open).unwrap();
        let json = rest
            .strip_suffix(&tail)
            .ok_or("门户宿主管理区有外部改动，暂停同步")?;
        if !suffix.contains(&view) {
            return Err("门户显示区发生变化，暂停同步".into());
        }
        (
            prefix,
            serde_json::from_str(json).map_err(|_| "门户历史记录格式异常，暂停同步")?,
        )
    } else {
        if html.contains("workbenchPortalHistory")
            || html.contains("ai-workbench:portal-history")
            || html.contains("ai-workbench:end-portal-history")
        {
            return Err("门户包含不完整的宿主管理区".into());
        }
        (prefix, Vec::new())
    };
    history.retain(|entry| entry.version != version);
    history.insert(0, release);
    let json = serde_json::to_string(&history)
        .map_err(|err| err.to_string())?
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let suffix = if managed {
        suffix.to_owned()
    } else {
        suffix.replacen(VIEW_ANCHOR, &view, 1)
    };
    Ok((
        format!("{prefix}{open}{json}{tail}{DATA_ANCHOR}{suffix}"),
        version,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> String {
        format!("<script>\nvar DATA = {{changelog:{{markdown:'prior history'}}}};\n{DATA_ANCHOR}\n{VIEW_ANCHOR}\n</script>")
    }

    #[test]
    fn portal_preserves_history_and_is_idempotent_across_checkouts() {
        let original = template();
        let markdown = "# Updates\n## v1.0 · First\nChanged <header> & shelf\n";
        let first = render(&original, markdown, 3, 3).unwrap().0;
        assert!(
            first.contains("prior history")
                && first.contains(r"Changed \u003cheader\u003e \u0026 shelf")
        );
        assert_eq!(render(&first, markdown, 3, 3).unwrap().0, first);
        let crlf = first.replace('\n', "\r\n");
        assert_eq!(
            render(&original.replace('\n', "\r\n"), markdown, 3, 3)
                .unwrap()
                .0,
            crlf
        );
        assert_eq!(render(&crlf, markdown, 3, 3).unwrap().0, crlf);
        let next = render(&first, "## v1.1 · Second\nCurrent", 2, 2).unwrap().0;
        let edited = render(&next, "## v1.1 · Second\nRevised", 2, 2).unwrap().0;
        assert_eq!(edited.matches("v1.1").count(), 1);
        assert!(edited.find("v1.1").unwrap() < edited.find("v1.0").unwrap());
        assert!(edited.contains("Revised") && !edited.contains("Current"));
    }

    #[test]
    fn portal_refuses_ambiguous_templates_and_invalid_or_cross_release_excerpts() {
        let template = template();
        let markdown = "## v1 · Current\nChange\n## v0\nOther";
        for html in [
            template.replace(DATA_ANCHOR, ""),
            format!("{template}{DATA_ANCHOR}"),
            format!("{template}{VIEW_ANCHOR}"),
            format!("{template}{CLOSE}"),
        ] {
            assert!(render(&html, markdown, 2, 2).is_err());
        }
        let managed = render(&template, markdown, 2, 2).unwrap().0;
        assert!(render(
            &managed.replace("summary.textContent", "altered"),
            markdown,
            2,
            2
        )
        .is_err());
        for (start, end) in [(0, 1), (1, 1), (2, 3), (4, 4), (2, 32)] {
            assert!(render(&template, markdown, start, end).is_err());
        }
        assert!(render(&template, "## not-a-version\nChange", 2, 2).is_err());
    }
}
