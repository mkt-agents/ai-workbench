//! 自适应思考强度：把「这一轮值不值得多花推理 token」变成可单测的纯策略。
//!
//! 后端协议层早已认识 low / medium / high（Anthropic budget_tokens、OpenAI
//! reasoning_effort），这里只决定桌面端 `auto` 时该给哪一档。显式档位原样透传，
//! 缺省 / `off` 保持旧行为（不开思考）。不支持的线路与预算不足由 model_budget /
//! model_turn 继续静默降级，本模块不处理 IO，也不感知模型名称。

/// 把请求里的思考档位解析成实际下发的 low / medium / high（`None` = 不开）。
///
/// - `requested`：`off` / `auto` / `low` / `medium` / `high`；缺省与未知值按关闭处理。
/// - `has_tools`：本轮是否带工具。纯文本任务不开思考，避免为简单润色增加延迟。
/// - `mode`：任务模式（空 = Code 轨自动，不收窄工具）。
/// - `plan_locked` / `review_locked`：先规划或续跑核对阶段，需要更强的推理。
/// - `repair_stage`：验证失败后的修复提醒轮次（> 0 时升到 high）。
pub(crate) fn resolve(
    requested: Option<&str>,
    has_tools: bool,
    mode: &str,
    plan_locked: bool,
    review_locked: bool,
    repair_stage: u8,
) -> Option<&'static str> {
    let level = requested.map(str::trim).unwrap_or("").to_ascii_lowercase();
    match level.as_str() {
        "low" => return Some("low"),
        "medium" => return Some("medium"),
        "high" => return Some("high"),
        "off" | "" => return None,
        "auto" => {}
        // 不认识的档位不猜：按关闭处理，行为与旧调用方一致。
        _ => return None,
    }
    if !has_tools {
        return None;
    }
    let mode = mode.trim().to_ascii_lowercase();
    if mode == "chat" {
        return None;
    }
    if plan_locked || review_locked || repair_stage > 0 {
        return Some("high");
    }
    match mode.as_str() {
        // 文档 / 数据多为单轮整理与抽取，低档足够；其余带工具任务用中档。
        "doc" | "data" => Some("low"),
        _ => Some("medium"),
    }
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn explicit_levels_pass_through_even_without_tools() {
        assert_eq!(resolve(Some("low"), false, "chat", false, false, 0), Some("low"));
        assert_eq!(resolve(Some(" medium "), false, "chat", false, false, 0), Some("medium"));
        assert_eq!(resolve(Some("HIGH"), false, "chat", false, false, 0), Some("high"));
    }

    #[test]
    fn legacy_off_and_unknown_values_stay_off() {
        for value in [None, Some(""), Some("  "), Some("off"), Some("turbo")] {
            assert_eq!(resolve(value, true, "code", true, false, 2), None, "{value:?}");
        }
    }

    #[test]
    fn auto_skips_text_only_and_chat() {
        assert_eq!(resolve(Some("auto"), false, "code", false, false, 0), None);
        assert_eq!(resolve(Some("auto"), true, "chat", false, false, 0), None);
    }

    #[test]
    fn auto_picks_level_by_mode() {
        assert_eq!(resolve(Some("auto"), true, "doc", false, false, 0), Some("low"));
        assert_eq!(resolve(Some("auto"), true, "data", false, false, 0), Some("low"));
        assert_eq!(resolve(Some("auto"), true, "", false, false, 0), Some("medium"));
        assert_eq!(resolve(Some("auto"), true, "code", false, false, 0), Some("medium"));
        assert_eq!(resolve(Some("auto"), true, "research", false, false, 0), Some("medium"));
        assert_eq!(resolve(Some("auto"), true, "ops", false, false, 0), Some("medium"));
    }

    #[test]
    fn planning_review_and_repair_escalate_to_high() {
        assert_eq!(resolve(Some("auto"), true, "code", true, false, 0), Some("high"));
        assert_eq!(resolve(Some("auto"), true, "doc", false, true, 0), Some("high"));
        assert_eq!(resolve(Some("auto"), true, "doc", false, false, 1), Some("high"));
        // 显式档位不会被 auto 规则改写。
        assert_eq!(resolve(Some("low"), true, "code", true, false, 2), Some("low"));
    }
}
