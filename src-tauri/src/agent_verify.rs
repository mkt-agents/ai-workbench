//! 验证闸门：Code 任务改过工作区后，结束前必须有与当前工作区一致的验证证据。
//!
//! 只做纯决策与提醒文案，不执行命令、不改变权限。真正的验证命令仍由模型通过
//! `run_command`（`verification=true`）发起，并走原有审批闸门与任务日志。

/// 每个任务回合最多提醒 / 要求修复的次数，避免模型在无法验证时反复绕圈。
pub(crate) const MAX_VERIFICATION_NUDGES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateDecision {
    /// 无变更，或验证证据已通过且仍然有效：正常结束。
    Pass,
    /// 需要继续一轮：`repair=true` 表示已有失败证据，先修复再重跑验证。
    Nudge { repair: bool },
    /// 提醒次数已用完：按证据记录中断，等待用户续跑。
    GiveUp,
}

/// `status` 来自 `agent_task::Verification`：`unverified` / `passed` / `failed` / `stale`。
pub(crate) fn decide(mutated: bool, status: &str, nudges: u8) -> GateDecision {
    if status == "passed" || (!mutated && status == "unverified") {
        return GateDecision::Pass;
    }
    if nudges >= MAX_VERIFICATION_NUDGES {
        return GateDecision::GiveUp;
    }
    GateDecision::Nudge {
        repair: status == "failed",
    }
}

/// A host-authored reply prevents the rejected candidate from claiming success.
pub(crate) fn interruption(status: &str) -> (&'static str, &'static str) {
    match status {
        "failed" => (
            "verification_failed",
            "任务已暂停。验证仍未通过，可继续任务并修复失败项。",
        ),
        "stale" => (
            "verification_stale",
            "任务已暂停。验证已过期，可继续任务并针对当前工作区重新验证。",
        ),
        _ => (
            "verification_unverified",
            "任务已暂停。当前改动未验证，可继续任务并补充检查。",
        ),
    }
}

/// 回灌给模型的验证检查说明。失败证据会原样带上命令、退出码与截断后的输出。
pub(crate) fn nudge_message(
    repair: bool,
    command: Option<&str>,
    exit_code: Option<i32>,
    detail: Option<&str>,
) -> String {
    if repair {
        let command = command.unwrap_or("（未记录命令）");
        let code = exit_code
            .map(|value| value.to_string())
            .unwrap_or_else(|| "未知".into());
        let detail = detail
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or("（没有保留失败输出）");
        format!(
            "【验证检查】上一次验证没有通过：命令 `{command}`，退出码 {code}。失败输出摘要：\n{detail}\n\
请先根据输出修复问题，再重新运行能覆盖本次改动的验证命令（run_command 并设置 verification=true）。\
如果这是环境或权限导致的暂时失败，请如实说明；不要声称已经通过。"
        )
    } else {
        "【验证检查】你已经修改了工作区，但还没有与当前改动一致的验证证据。\
请在结束前运行最小但有效的验证命令（例如相关测试、构建、类型检查或 lint，并在 run_command 中设置 verification=true）。\
如果项目没有可运行的检查，或验证命令未获批准，请在最终回答里明确说明「未验证」及原因；不要声称已经通过。"
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_mutation_or_passed_evidence_finishes_normally() {
        assert_eq!(decide(false, "unverified", 0), GateDecision::Pass);
        assert_eq!(
            decide(false, "failed", 0),
            GateDecision::Nudge { repair: true }
        );
        assert_eq!(decide(true, "passed", 0), GateDecision::Pass);
        assert_eq!(decide(true, "passed", 2), GateDecision::Pass);
    }

    #[test]
    fn unverified_and_stale_ask_for_a_check() {
        assert_eq!(
            decide(true, "unverified", 0),
            GateDecision::Nudge { repair: false }
        );
        assert_eq!(
            decide(true, "stale", 0),
            GateDecision::Nudge { repair: false }
        );
        assert_eq!(
            decide(true, "stale", 1),
            GateDecision::Nudge { repair: false }
        );
    }

    #[test]
    fn failed_evidence_asks_for_repair_then_gives_up_at_the_cap() {
        assert_eq!(
            decide(true, "failed", 0),
            GateDecision::Nudge { repair: true }
        );
        assert_eq!(
            decide(true, "failed", 1),
            GateDecision::Nudge { repair: true }
        );
        assert_eq!(
            decide(true, "failed", MAX_VERIFICATION_NUDGES),
            GateDecision::GiveUp
        );
        assert_eq!(decide(true, "unverified", 9), GateDecision::GiveUp);
    }

    #[test]
    fn messages_carry_failure_evidence_and_never_claim_success() {
        let repair = nudge_message(true, Some("npm test"), Some(1), Some("3 tests failed"));
        assert!(
            repair.contains("npm test")
                && repair.contains("退出码 1")
                && repair.contains("3 tests failed")
        );
        let verify = nudge_message(false, None, None, None);
        assert!(verify.contains("verification=true"));
        assert!(verify.contains("未验证"));
        assert!(verify.contains("不要声称已经通过"));
    }
}
