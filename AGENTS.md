# 字幕小隊協作指引

用繁中白話溝通。只改本庫，保留相鄰的 `llm-subtrans` 與使用者原檔。不讀 `.env`，未經同意不推送。

查程式結構時，`codebase-memory` 指定 `project="subtitle-crew"`，先核對 `index_status.root_path` 與本庫根目錄相同。查補翻、手改或續審時看[補翻導覽](.agents/skills/subtitle-crew-dev/SKILL.md#補翻導覽)。

查圖前與交付前依[Graphify 智慧同步](.agents/skills/subtitle-crew-dev/SKILL.md#graphify-智慧同步)自動比對本機圖譜，處理待核對的文件與圖層。

## 分工

- 工作流程與架構由 GPT-6.3 Astra high 主導，向 AGY Carbon high 諮詢。介面與美感由 Astra high 主導，向 AGY Neon high 取得第二意見。
- 調查、測試設計、程式碼審查和 CI 設計由 Astra medium 負責。深入調查可提高到 high。
- 撰寫程式、腳本及實作修正交給 GPT-6.1 Terra medium。混合任務分開派工，每人明列負責的檔案。AGY 只提供意見，工具不可用時說明缺口。

## 操作流程

**每次改版都必須核對翻譯流程和 UI。** 只要流程有變，同次更新引導頁、工作台、角色、說明與測試。顯示的路線須共用引擎判斷，當前動作和進度取自實際事件。漏掉分支、把略過當完成或與實際執行不符，禁止交付。依[同步驗收](docs/驗收.md#每次改版核對翻譯流程)複核。

正式 UI、原型與示意圖只用現行小隊全員或其中的角色，素材取自 `assets/crew/` 和現行小隊標誌。不可再用早期單貓圖或重畫成舊造型。

首頁直接開自己的影片或字幕，不放練習題。讓初次使用的國中生從選檔、翻譯、確認到存檔都看得出下一步。進階設定預設收合。

匯入或審校取消、失敗時保留進度，晚到結果不得覆蓋人工修改。未翻與待確認分開計數，處理完可直接存檔。

## 交付前

- 開發與驗收必用 [.agents/skills/subtitle-crew-dev/SKILL.md](.agents/skills/subtitle-crew-dev/SKILL.md)，流程改動時同步更新。
- 根目錄跑 `./scripts/check.sh`。只排查介面可單跑 `./scripts/gui-smoke.sh`。改介面要看 1200×760 和 980×660 的長句換行與按鈕。改翻譯流程按[驗收清單](docs/驗收.md)測切換、取消與重試。
- 自動驗收用合成資料與本機模擬。真實字幕或模型須先確認授權。字幕、金鑰和含原文截圖不得入庫。
- 分列通過、失敗與跳過項目。`--no-gui` 未驗介面，模擬翻譯未驗品質。
