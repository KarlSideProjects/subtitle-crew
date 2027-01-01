pub(super) const SCREEN_CARD_PROMPT: &str = "將每筆畫面英文翻譯成自然的繁體中文。只回傳 JSON 物件，鍵為原 ID，值為譯文；不得新增、遺漏或合併項目。保留原意，不要解釋。\n";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Overview,
    Prompt,
    Rules,
}

pub(super) fn prompt_intro(
    station: usize,
    legacy: bool,
    names_skipped: bool,
    review_off: bool,
    smart: bool,
    hybrid: bool,
) -> &'static str {
    if legacy && (station == 4 || station == 5) {
        return "舊工作略過這一站，不會送出提示詞。";
    }
    match station {
        0 => "內嵌文字與 SRT 由程式直接讀取。語音辨識使用本機 Cohere Transcribe 2。這站不送翻譯提示詞。",
        1 if names_skipped => "目前略過名詞整理，不會送出提示詞。",
        1 => "送出分段原文與相關設定，請模型找人名、地名、機構與專門用語，排除一般稱謂，回傳名詞清單。",
        2 if hybrid => "初翻由外部原版 llm-subtrans 執行；下方節錄程式旁指示檔的 instructions 區段，實際提示詞另由原版程式組合。",
        2 if smart => "送出本批原文、詞表與翻譯要求，請模型逐句翻譯。本輪已有成功譯句時，可恢復的內容或格式錯誤所留下的未翻句，會在審校前各再送最多兩次單句翻譯，第二次附上退回原因，仍須通過驗證。這裡顯示同一套翻譯提示詞節錄，不含本片資料。",
        2 => "送出本批原文、詞表與翻譯要求，請模型逐句翻譯。一般初譯也附上相鄰字幕，快速初譯省略前後文。啟用草稿比對時會比較兩版。",
        3 if review_off => "目前自動審校關閉，不會自動送出審校提示詞。",
        3 => "送出原文、譯文、上下文與相關詞表，請模型找問題或提出修正。智慧分流也附相鄰句與預檢原因，要求核對動作方向、否定和確定程度。失敗句會單獨補審；中風險補審的前後文只供參考，不附編號。這裡只顯示引擎指令節錄，不含本片資料。",
        4 => "技術全檢由程式比對，不送模型。",
        5 => "「優先抽查」送出沒標疑點的句子，前後各附 6 句，Q4 模型附 3 句，本機 Strata 的 Qwen 在思考模式為「自動」時會先低度推理；選擇模型評讀時送出全片。兩者都附原文、譯文及上下文，回傳涵蓋的編號與問題、雙側引文；匯入評讀則不送出。",
        _ => "匯出由程式處理，不送模型。",
    }
}

pub(super) fn rules(
    station: usize,
    legacy: bool,
    names_skipped: bool,
    review_off: bool,
    smart: bool,
    hybrid: bool,
) -> &'static str {
    if legacy && (station == 4 || station == 5) {
        return "舊工作沒有新案原始基準，略過技術全檢與集中終審；請自行校對後另存。";
    }
    match station {
        0 => "程式讀取字幕編號、時間與文字。語音辨識只處理選取的音軌，未產生有效字幕時會提示重試。",
        1 if names_skipped => "此站略過，沒有名詞掃描或模型分級；可自行查看詞表。",
        1 => "程式只保留原詞出現在本批字幕、含字母且原詞與譯名合法的候選；格式錯誤會重試或拆批。不同譯名、歧義或短詞等列待確認，既有譯名優先。模型結果並非固定。",
        2 if hybrid => "核對輸出為 UTF-8、字幕數量、順序、編號、時間碼、非空與 SRT 格式，並要求原版程式回報全部完成。原版報錯即使顯示完成也會停止並保留進度，不會切回內建初譯。模型譯文不固定。",
        2 if smart => "規則按編號核對回覆、語言與指定詞；缺漏會重試，必要時拆批。本輪已有成功譯句時，可恢復的內容或格式錯誤留下的未翻句，在審校前各再補譯最多兩次，第二次附上退回原因，仍須通過驗證；仍有未翻句時先停在初譯，改列最多四種譯法，只確認含中文、長度合理且不重複，標籤不符會去除標籤，通過原檢查的排前面。這些譯法可能沒通過檢查，由你挑選、自己填或略過沿用第一種，補齊後才開始智慧審校。模型譯文不固定。",
        2 => "規則按編號核對回覆、語言與指定詞；缺漏會重試，必要時拆批。仍失敗的句子留待重試。模型譯文不固定。",
        3 if review_off => "自動審校關閉，不會自動選句或比較；仍可自行查看譯文。",
        3 if smart => "模型將句子分低、中、高風險；程式預檢譯文與詞表，命中時把低風險提高為中風險。固定檢查只對部分明確的方向、詞義和確定程度差異提出提醒，不能證明譯文正確。候選須通過格式與詞表保護，且交換順序兩次比對都選新譯，才提出建議；字幕、模型與設定不變時，存檔重開可保留成功結果並續審未完成的部分；受修改影響的字幕與上下文須重驗；最後一次連風險快篩的前後文也不附編號，單句可回一筆物件或陣列。中風險補審的前後文不附編號，只能回覆指定的句子，越界仍拒收。無效回覆列為失敗。建議由人決定。",
        3 => "規則檢查候選格式與指定名詞，證據須逐字來自對應原文或譯文。不合格候選不採用；故事路線通過檢查可直接寫回。模型判斷不固定。",
        4 => "核對原始時間軸和鎖定內容。依實際輸出文字計算閱讀速度，清除格式後整句空白須補上譯文才能通過。英文殘留按去標籤後的英文字母計算：排除常見縮寫與單字母，至少四字母且超過字母數字的一半才標記。另標記句號、行末逗號、刪節號及簡體等問題。已知影格率才檢查兩影格間距；未知則標待確認；英文、標點與閱讀問題列入待確認，並非結構錯誤。閱讀超標與英文原文為團隊、譯文出現「一個人馬」時只提示人工確認，不自動重翻、改字或時間。",
        5 => "評讀引文須逐字對應目標句，並核對對話行別；可換算的數量一致或符合核定詞表時，只反證該項問題。一頁只列有疑點的句子，同一組候選、同一個名詞或同文同譯合成一題。綠色是現在會匯出的譯文，點「目前譯文」或「AI 建議」才記成你確認過，AI 建議不會自動套用。沒有標出疑點的句子不必按，也不會記成人工確認，沒有疑點不代表一定正確。「優先抽查」另外列出背景重讀後覺得可疑的句子，AI 的引文對不上或讀不出結果時不列題、另計句數；改過字就要重讀。這些句子選看，不算未確認，也不擋匯出。按 P 確認綠色譯文並前進，左右方向鍵可換題。未確認的照綠色譯文匯出 SRT 或 ASS，並註明句數。缺譯的句子會擋下匯出。重播結果一致也不代表譯文正確。引文存在不代表評語正確，證據不符仍待人工確認。低風險疑點與分層抽樣混在同一次盲審，先看英中與前後文、完成判定後才看評讀。不確定不能算通過。改字後須重檢；匯入評讀不發送請求，字卡預設關閉。",
        _ if legacy => "依原順序與時間另存副本，不要求新案終審。寫入成功才顯示已存檔。",
        _ => "繁中字形整理只用於副本，保護「違背」不被誤轉成「違揹」；SRT 保留毫秒，ASS 依樣式分行並取到 0.01 秒。正式匯出前核對終審決定是否仍適用。寫入成功才顯示已存檔。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screen_card_prompt_matches_script() {
        let line = include_str!("../scripts/screen_cards.py")
            .lines()
            .find(|line| line.starts_with("PROMPT = '"))
            .unwrap();
        let escaped = SCREEN_CARD_PROMPT.replace('\n', "\\n");
        assert_eq!(line, format!("PROMPT = '{escaped}'"));
    }
    #[test]
    fn branches_are_explicit() {
        assert!(Tab::default() == Tab::Overview);
        assert!(rules(4, true, false, false, false, false).contains("略過"));
        assert!(rules(3, false, false, true, false, false).contains("關閉"));
        assert!(rules(3, false, false, false, true, false).contains("低風險提高"));
        assert!(rules(5, false, false, false, false, false).contains("引文存在不代表評語正確"));
        assert!(rules(5, false, false, false, false, false).contains("同一次盲審"));
        assert!(
            rules(5, false, false, false, false, false).contains("重播結果一致也不代表譯文正確")
        );
        let final_rules = rules(5, false, false, false, false, false);
        assert!(final_rules.contains("AI 建議不會自動套用"));
        assert!(final_rules.contains("不會記成人工確認"));
        assert!(final_rules.contains("按 P 確認綠色譯文"));
        assert!(final_rules.contains("缺譯的句子會擋下匯出"));
        assert!(rules(6, false, false, false, false, false).contains("保護「違背」"));
        assert!(rules(3, false, false, false, false, false).contains("逐字"));
        assert!(rules(1, false, true, false, false, false).contains("略過"));
        assert!(prompt_intro(1, false, true, false, false, false).contains("不會送出"));
        assert!(rules(6, true, false, false, false, false).contains("不要求新案終審"));
        assert!(rules(4, false, false, false, false, false).contains("影格率"));
        assert!(rules(2, false, false, false, false, true).contains("報錯即使顯示完成也會停止"));
        assert!(rules(2, false, false, false, true, false).contains("審校前各再補譯最多兩次"));
        assert!(rules(2, false, false, false, true, false).contains("略過沿用第一種"));
        assert!(rules(2, false, false, false, true, false).contains("仍有未翻句時先停在初譯"));
        assert!(rules(3, false, false, false, true, false).contains("存檔重開可保留成功結果"));
        assert!(!rules(2, false, false, false, false, false).contains("審校前各再補譯最多兩次"));
        assert!(!rules(2, false, false, false, true, true).contains("審校前各再補譯最多兩次"));
        assert!(prompt_intro(2, false, false, false, true, false).contains("審校前各再送最多兩次"));
        assert!(!prompt_intro(2, false, false, false, true, true).contains("審校前各再送最多兩次"));
    }
}
