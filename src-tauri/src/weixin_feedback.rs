//! Chat-friendly delivery policy for a transport that appends messages instead
//! of replacing a progress bubble. No model text or wall-clock sleeps here.
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeedbackKind {
    Received,
    Queued,
    EngineStart,
    Working,
}

impl FeedbackKind {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "received" => Self::Received,
            "queued" => Self::Queued,
            "engine_start" => Self::EngineStart,
            "working" => Self::Working,
            _ => return None,
        })
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Queued => "queued",
            Self::EngineStart => "engine_start",
            Self::Working => "working",
        }
    }
}

#[derive(Default)]
pub(crate) struct FeedbackState {
    started: Option<Duration>,
    last_visible: Option<Duration>,
    receipts: bool,
    queued: bool,
    engine_start: bool,
    updates: u32,
    finished: bool,
}

impl FeedbackState {
    /// Call only after a successful platform send. A failed send never consumes
    /// the receipt or delays the next useful status attempt.
    pub(crate) fn delivered(&mut self, kind: FeedbackKind, now: Duration) {
        self.started.get_or_insert(now);
        self.last_visible = Some(now);
        match kind {
            FeedbackKind::Received => self.receipts = true,
            FeedbackKind::Queued => self.queued = true,
            FeedbackKind::EngineStart => self.engine_start = true,
            FeedbackKind::Working => self.updates = self.updates.saturating_add(1),
        }
    }
    pub(crate) fn finish(&mut self) {
        self.finished = true;
    }
    pub(crate) fn terminal(&self) -> bool {
        self.finished
    }
    pub(crate) fn approval_delivered(&mut self, now: Duration) {
        self.started.get_or_insert(now);
        self.last_visible = Some(now);
    }
    pub(crate) fn message(
        &self,
        kind: FeedbackKind,
        now: Duration,
        awaiting_approval: bool,
    ) -> Option<String> {
        if self.finished || awaiting_approval {
            return None;
        }
        match kind {
            FeedbackKind::Received if !self.receipts && !self.queued=>Some("已收到，正在处理。\n你可以发送「进度」查看状态，发送「停止」取消。".into()),
            FeedbackKind::Queued if !self.queued=>Some("这条消息已收到，正在排队；上一条处理完后会接着回复。\n不用重复发送，也可以发送「进度」查看状态。".into()),
            FeedbackKind::EngineStart if !self.engine_start=>Some("正在启动 AI 引擎，首次准备可能需要几十秒；准备好后会继续处理。".into()),
            FeedbackKind::Working=>{
                // 30s before the first update, then 60s, then at most once per
                // two minutes. Tool/thought bursts cannot create extra messages.
                let spacing=match self.updates {0=>30,1=>60,_=>120};
                if self.last_visible.is_some_and(|last|now.saturating_sub(last)<Duration::from_secs(spacing)){return None;}
                let elapsed=now.saturating_sub(self.started.unwrap_or(now)).as_secs();
                let elapsed=if elapsed<60{format!("{elapsed}秒")}else{format!("{}分{}秒",elapsed/60,elapsed%60)};
                Some(format!("还在处理这条消息，已用时 {elapsed}。\n完成后会直接回复；可发送「进度」查看详情或「停止」取消。"))
            },
            _=>None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(s: u64) -> Duration {
        Duration::from_secs(s)
    }
    #[test]
    fn receipt_queue_and_slow_progress_are_bounded_per_request() {
        let mut state = FeedbackState::default();
        assert!(state
            .message(FeedbackKind::Received, at(0), false)
            .unwrap()
            .contains("已收到"));
        state.delivered(FeedbackKind::Received, at(0));
        assert!(state
            .message(FeedbackKind::Received, at(1), false)
            .is_none());
        assert!(state
            .message(FeedbackKind::Working, at(29), false)
            .is_none());
        assert!(state
            .message(FeedbackKind::Working, at(30), false)
            .is_some());
        state.delivered(FeedbackKind::Working, at(30));
        assert!(state
            .message(FeedbackKind::Working, at(60), false)
            .is_none());
        assert!(state
            .message(FeedbackKind::Working, at(90), false)
            .is_some());
        state.delivered(FeedbackKind::Working, at(90));
        assert!(state
            .message(FeedbackKind::Working, at(209), false)
            .is_none());
        assert!(state
            .message(FeedbackKind::Working, at(210), false)
            .is_some());
        assert!(state
            .message(FeedbackKind::Queued, at(211), false)
            .unwrap()
            .contains("排队"));
        state.delivered(FeedbackKind::Queued, at(211));
        assert!(state
            .message(FeedbackKind::Queued, at(212), false)
            .is_none());
        state.finish();
        for kind in [
            FeedbackKind::Received,
            FeedbackKind::Queued,
            FeedbackKind::EngineStart,
            FeedbackKind::Working,
        ] {
            assert!(state.message(kind, at(1000), false).is_none());
        }
    }
    #[test]
    fn approvals_pause_unsolicited_feedback_and_failed_send_can_retry() {
        let mut state = FeedbackState::default();
        assert!(state
            .message(FeedbackKind::Received, at(0), false)
            .is_some());
        assert!(state
            .message(FeedbackKind::Received, at(1), false)
            .is_some());
        state.delivered(FeedbackKind::Received, at(1));
        assert!(state.message(FeedbackKind::Working, at(40), true).is_none());
        state.approval_delivered(at(40));
        assert!(state
            .message(FeedbackKind::Working, at(50), false)
            .is_none());
        assert!(state
            .message(FeedbackKind::Working, at(70), false)
            .is_some());
    }
    #[test]
    fn two_requests_do_not_share_throttling_or_terminal_state() {
        let mut first = FeedbackState::default();
        let second = FeedbackState::default();
        first.delivered(FeedbackKind::Received, at(0));
        first.finish();
        assert!(first
            .message(FeedbackKind::Received, at(1), false)
            .is_none());
        assert!(second
            .message(FeedbackKind::Received, at(1), false)
            .is_some());
    }
}
