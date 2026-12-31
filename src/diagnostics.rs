use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Translation,
    Story,
    Review,
    Usage,
    SmartReview,
    SmartScreening,
    SmartEditing,
    SmartVoting,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Cancelled,
    Language,
    Format,
    Authentication,
    Quota,
    Service,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextAction {
    Retry,
    Resume,
    CheckCredentials,
    CheckUsage,
    ReviewAndRetry,
    CheckService,
    Investigate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureDiagnostic {
    pub cue_id: Option<usize>,
    pub stage: Stage,
    pub attempt: usize,
    pub reason: Reason,
    pub recoverable: bool,
    pub next_action: NextAction,
}

impl FailureDiagnostic {
    pub fn new(
        cue_id: Option<usize>,
        stage: &str,
        attempt: usize,
        error: &str,
        retrying: bool,
    ) -> Self {
        let reason = match error {
            "已取消" | "已停止" | "取消核對" => Reason::Cancelled,
            "Language validation failed"
            | "譯文可能含有未翻譯內容"
            | "譯文缺少指定專名"
            | "譯文缺少必須保留的代號" => Reason::Language,
            "Invalid translation response"
            | "Missing index"
            | "Missing translation"
            | "Duplicate or invalid index"
            | "Missing subtitle"
            | "格式不合"
            | "Invalid provider response"
            | "Missing provider response" => Reason::Format,
            "Provider returned HTTP 401 Unauthorized" | "Provider returned HTTP 403 Forbidden" => {
                Reason::Authentication
            }
            "Provider returned HTTP 429 Too Many Requests"
            | "Usage limit reached"
            | "Usage limit reached or usage unavailable"
            | "Pricing required for budget"
            | "Usage unavailable"
            | "Usage unavailable; run stopped" => Reason::Quota,
            "Request failed" | "Unable to initialize HTTP client" => Reason::Service,
            status
                if status
                    .strip_prefix("Provider returned HTTP ")
                    .and_then(|s| s.split_whitespace().next())
                    .and_then(|s| s.parse::<u16>().ok())
                    .is_some_and(|code| (500..600).contains(&code)) =>
            {
                Reason::Service
            }
            _ => Reason::Unknown,
        };
        let recoverable = retrying || !matches!(reason, Reason::Authentication | Reason::Cancelled);
        let next_action = if retrying {
            NextAction::Retry
        } else {
            match reason {
                Reason::Cancelled => NextAction::Resume,
                Reason::Authentication => NextAction::CheckCredentials,
                Reason::Quota => NextAction::CheckUsage,
                Reason::Format | Reason::Language => NextAction::ReviewAndRetry,
                Reason::Service => NextAction::CheckService,
                Reason::Unknown => NextAction::Investigate,
            }
        };
        let stage = match stage {
            "translation" => Stage::Translation,
            "story" => Stage::Story,
            "review" => Stage::Review,
            "usage" => Stage::Usage,
            "smart_screening" => Stage::SmartScreening,
            "smart_editing" => Stage::SmartEditing,
            "smart_voting" => Stage::SmartVoting,
            _ => Stage::SmartReview,
        };
        Self {
            cue_id,
            stage,
            attempt,
            reason,
            recoverable,
            next_action,
        }
    }
    fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Translation => "初譯與補譯",
            Stage::Story => "故事分析",
            Stage::Review => "審校",
            Stage::Usage => "用量檢查",
            Stage::SmartReview => "智慧審校",
            Stage::SmartScreening => "智慧審校分流",
            Stage::SmartEditing => "智慧審校修訂",
            Stage::SmartVoting => "智慧審校比較",
        }
    }

    fn reason_name(&self) -> &'static str {
        match self.reason {
            Reason::Cancelled => "工作已停止",
            Reason::Language => "譯文未通過語言或詞語檢查",
            Reason::Format => "模型回覆格式不符合要求",
            Reason::Authentication => "服務未接受認證",
            Reason::Quota => "用量已達限制或無法確認",
            Reason::Service => "無法正常連接或使用服務",
            Reason::Unknown => "無法判定原因",
        }
    }

    /// 說明失敗在哪一步、為什麼，不包含模型回覆或使用者資料。
    pub fn cause(&self) -> String {
        format!("{}：{}", self.stage_name(), self.reason_name())
    }

    /// 用固定文字顯示當時的狀況，不包含模型回覆或使用者資料。
    pub fn display_history(&self) -> String {
        let cue = self
            .cue_id
            .map_or_else(|| "整體工作".to_owned(), |id| format!("字幕 #{id}"));
        let (stage, reason) = (self.stage_name(), self.reason_name());
        let action = match self.next_action {
            NextAction::Retry => "系統安排重試",
            NextAction::Resume => "可重新開始工作",
            NextAction::CheckCredentials => "檢查服務憑證",
            NextAction::CheckUsage => "檢查用量或限制設定",
            NextAction::ReviewAndRetry => "檢查後重試",
            NextAction::CheckService => "檢查服務連線",
            NextAction::Investigate => "檢查服務與設定後再試",
        };
        let attempt = if self.attempt == 0 {
            "未記錄次數".to_owned()
        } else {
            format!("第 {} 次", self.attempt)
        };
        format!("{cue} · {stage} · {attempt}\n當時：{reason}；當時的下一步：{action}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_events_have_deterministic_reason_codes() {
        for (error, expected) in [
            ("Missing subtitle", Reason::Format),
            ("Language validation failed", Reason::Language),
            (
                "Provider returned HTTP 401 Unauthorized",
                Reason::Authentication,
            ),
            (
                "Provider returned HTTP 403 Forbidden",
                Reason::Authentication,
            ),
            (
                "Provider returned HTTP 429 Too Many Requests",
                Reason::Quota,
            ),
            ("Usage unavailable; run stopped", Reason::Quota),
            ("譯文缺少指定專名", Reason::Language),
            ("譯文缺少必須保留的代號", Reason::Language),
            ("Usage limit reached", Reason::Quota),
            ("Request failed", Reason::Service),
            (
                "Provider returned HTTP 503 Service Unavailable",
                Reason::Service,
            ),
            ("已取消", Reason::Cancelled),
        ] {
            assert_eq!(
                FailureDiagnostic::new(Some(7), "translation", 1, error, false).reason,
                expected
            );
        }
    }
    #[test]
    fn history_uses_plain_safe_text() {
        let d = FailureDiagnostic::new(
            Some(7),
            "translation",
            2,
            "Language validation failed",
            true,
        );
        assert_eq!(
            d.display_history(),
            "字幕 #7 · 初譯與補譯 · 第 2 次\n當時：譯文未通過語言或詞語檢查；當時的下一步：系統安排重試"
        );
        let unknown = FailureDiagnostic::new(None, "usage", 0, "secret-key raw subtitle", false)
            .display_history();
        assert!(unknown.contains("整體工作") && unknown.contains("未記錄次數"));
        assert!(!unknown.contains("secret-key") && !unknown.contains("raw subtitle"));
    }
    #[test]
    fn failure_diagnostics_do_not_store_sensitive_errors() {
        let diagnostic = FailureDiagnostic::new(
            Some(7),
            "translation",
            1,
            "secret-key private subtitle raw error",
            false,
        );
        let json = serde_json::to_string(&diagnostic).unwrap();
        let injected = json.replace("unknown", "secret-key");
        assert!(serde_json::from_str::<FailureDiagnostic>(&injected).is_err());
        assert!(
            !json.contains("secret-key")
                && !json.contains("private subtitle")
                && !json.contains("raw error")
        );
    }
}
