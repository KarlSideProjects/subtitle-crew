---
name: subtitle-crew-dev
description: 開發、修改或驗收字幕小隊 subtitle-crew 時使用。涵蓋 Rust、GPUI、七站接力進度卡、各站字幕下載、正式匯出完成提示、角色分層與多動作動畫、字幕翻譯、專名字庫、跨集共用、智慧審校、OpenCC、影片取軌、Cohere 聽寫、GPU 顯存與本機模型驗收。
---

# 字幕小隊開發

先讀根目錄 [AGENTS.md](../../../AGENTS.md)。原始字幕留在私人驗收目錄，未經同意不上傳。真實輸入、模型輸出、截圖、個人路徑與憑證不入庫。

## Graphify 智慧同步

開始查圖前與交付前主動跑 `python3 -I -B scripts/graphify_sync.py`。未啟用即略過，設定見[版本管理](../../../docs/版本管理.md#graphify-智慧同步)。不要逐次存檔建圖。

- 逐一核對列出的文件、SVG 和刪除後的舊關係。自動抽取無法判斷七站語意或角色分層。必要時修訂本機 `graphify-out/.graphify_semantic.json`，加 `--force` 重建。確認來源、關係與離線圖正確後才用 `--reviewed` 清除待核對清單。
- 曾遇到單行修改後增量更新漏掉跨檔呼叫。維持完整關係重算與逐檔快取，不能只靠變更行數或最新提交判斷。建圖中途變更、失敗或驗證未過，均應保留上次成功結果。
- 改鉤子或同步策略時，跑 `python3 -B scripts/test_graphify_sync.py` 和 `python3 -B scripts/test_graphify_build.py`，另在啟用環境實跑兩次，第二次須略過建圖。確認離線頁能開啟、跨檔呼叫與七站關係仍在，私人資料未入圖。

## 按任務選讀

審校定名為「智慧審校」。首頁、引導頁、工作台與說明都不加版號，不提供舊版選單。讀取舊進度時保留相容欄位。清理舊程式前先查呼叫端、存讀和回歸測試，將仍能重現的錯誤保留為合成案例。

改到派工、補缺、取消、進度存讀、工站顯示或失敗診斷時，依[續跑與取消案例](references/回歸案例.md#未翻句與審校失敗同時出現)驗證目標編號、重開後失效範圍、狀態與下一步。改 GUI 事件斷言要先注入禁止事件並確認驗收會失敗。

命令從儲存庫根目錄執行。跨領域須合併閱讀。下文「驗收」指 [docs/驗收.md](../../../docs/驗收.md)。

- **逐字稿**　依[逐字稿驗收](../../../docs/介面驗收.md#逐字稿校對)測首頁、準備頁與工作台。影片與音訊共用選軌和準備頁，並列校對和直接翻譯，不加翻譯工站。預設只列待確認，改字提示就近顯示。人工確認先寫救援副本，失敗留在當句，不碰翻譯 Cue、歷史、鎖定或時間軸。未完成只可另存草稿。無既有進度才提供「用校對稿翻譯」，選用後先備份再同步全文與基準，不重跑辨識。下載與恢復原文都取最初聽寫。
  - 核對 SRT 雜湊和句子編號才採用信心資料。缺分、有分數句子的最低兩成（進位，排除 ≥ 0.9）和本機 Qwen4 的 1、2 級合併去重。型號、位址依 README，每批最多 10 句，逐句獨立判斷，禁止模型改寫。取消、回覆錯誤或模型不符時保留已驗證批次，只補未檢查且未人工確認的句子。
- **無字幕影片**　依[音軌驗收](../../../docs/介面驗收.md#無字幕影片選音軌)查實際串流編號、延遲與取消。完全沒有內嵌字幕才自動列音軌，已讀文字字幕須主動選「改用音軌聽寫」。選軌後本機 Cohere Transcribe 2 自動處理到準備頁。從 `target/gui-runs/` 核對兩種視窗的擷取進度、耗時、預覽和下載的原文 SRT。數字只取程序回報，預覽不入日誌。失敗保留原專案，不可擅換第一軌或上傳影音。
- **開檔、影片、片介、字庫、GPUI、進度**　讀[介面與字庫](references/介面與字庫.md)和 README「第一次操作」。準備頁和工作台的主按鈕直接翻譯，只有主動點「補充背景（選填）」才開片介。使用者未主動查詢，不得送出檔名。
  - **補充背景**　核對[片介流程和驗收](references/介面與字庫.md#片名辨識片介與本機模型)。預設顯示內建初譯的資料匯流圖，分批範例與提示詞比較預設收合。對照 `src/film.rs` 的 `Film::context` 和 `src/engine.rs` 的 `translate_batch`，不可把示例當成實際請求。
  - **正式匯出完成提示**　引導頁與工作台共用目前版本的正式寫檔結果。改字後提示重新匯出，未確認句數取匯出快照，工作台標記另列。改動時同步[操作手冊](../../../docs/操作手冊.md#匯出後如何確認完成)與[雙尺寸驗收](../../../docs/介面驗收.md#正式匯出完成提示)。
  - **各站下載**　先看[版本與操作](references/介面與字庫.md#各站字幕下載)，再跑[下載驗收](../../../docs/介面驗收.md#各站字幕下載)。第三站起沿用完成勾和完整譯文判斷。同步更新「工站說明」、下載確認框和[操作手冊](../../../docs/操作手冊.md#先下載某一站的字幕)。
  - **翻譯總耗時**　以本次開檔為範圍。測停止、續跑、自動補翻、單獨審校和換檔。引導頁與工作台共用[秒錶](../../../docs/介面驗收.md#翻譯總耗時)。用實際累計秒數畫秒針，停表顯示雙直線，計時結束顯示勾號。不得由秒錶推斷審校或匯出成功。勿用模型單次等待時間或整部影片長度代替。
- **七站進度卡與角色接力**　先跑 `./scripts/check.sh --crew`，再讀[進度卡接線與回歸](references/介面與字庫.md#進度卡接線與回歸)。用同一份工作狀態驅動左右欄，保留七站與略過分支。把分層美術輸出成程式使用的圖集，實機影片留作驗收。測試要能抓出只有合照在動、進度卡角色停住的情形。
- **小夥伴、分層 SVG、動畫原型與圖集**　先讀[小隊多動作驗收](references/介面與字庫.md#小隊多動作驗收)。全隊共用的新動作先用現行橘貓驗證，再擴充和複審全隊。分開回報原型、美術審查與正式介面接線結果。核對首屏時間、動作、透明邊界和提交漏圖。
- **缺譯、續跑、跨片或片介比較**　讀[跨片對照](references/跨片對照.md)和 [智慧審校評分標準](../../../README.md#智慧審校評分標準)。
- **智慧審校、抽樣、調參、早停、平行驗收**　讀[校訂驗收](references/校訂驗收.md)和對應驗收段落。
- **錯譯、重播、防護**　按主題與輪次讀[回歸案例](references/回歸案例.md)和 docs/experiments/README.md。新案例記入相關參考文件。
- **英翻繁中語意驗證**　依驗收[確定性語意檢查](../../../docs/譯文品質驗收.md#確定性語意檢查)及[校訂驗收](references/校訂驗收.md)分測語意錨點與意圖。固定原譯、規則及預期命中，離線重播比對輸出位元組與退出碼。生成和模型投票不能決定規則是否通過。合格候選須由使用者確認。
- **寫回、鎖定、版本、歷史、專案存讀**　先讀[字幕寫回](../cue-writeback/SKILL.md)並執行驗證。禁止只改雜湊通過檢查。
- **集中終審、草稿、正式匯出**　依[正式匯出驗收](../../../docs/終審驗收.md#正式匯出-srt)核對完成頁、工作台與補翻的一次操作存檔。少數失敗正式移交終審時仍要依本次選擇匯出，保留未確認，不得產生完整稽核快照。依[單次終審](references/單次終審.md)驗證一頁選擇題、同類合併、選擇即確認、自己改、取消確認、快捷鍵、返回續審、從終審、引導頁和工作台正式匯出 SRT、未確認句數註記、缺譯時另存草稿、長訊息首尾可讀、未存檔關閉保護、原軸、逐條評讀、待定詞、帶片抽查、例外及提交重播。優先抽查是選看，不得增加必看題數或擋下匯出，線上模型未按開始不得送出，依[優先抽查](../../../docs/終審驗收.md#優先抽查)驗。改模型、前後句數、批次、溫度或推理強度前，先讀[調整優先抽查參數](references/回歸案例.md#調整優先抽查參數)。用只有 SRT 的合成專案驗證正式匯出的檔名、文字和時間，並確認此路線無須評讀、盲審、規則例外或看片。含稽核紀錄的匯出用實際匯出的繁中副本比對評語。不得讓模型代簽、拿舊核准套新譯文或在簽核後改字。
- **閱讀提示與字卡補譯**　依[閱讀提示與畫面字卡](references/單次終審.md#閱讀提示與畫面字卡)驗收。字數、行數或閱讀速度超標只提示，不觸發縮寫、重翻或改軸。字卡預設關閉，關閉時不得取樣或啟動字卡模型。啟用後另存附加軌，不得寫回對白時間軸。
- **語音辨識、模型參數、Windows 或 Linux 發佈**　先看下方[發佈與功能導覽](#發佈與功能導覽)。
- **開影片或中斷取字幕**　跑 `./scripts/check.sh --loading`，依[影片中斷驗收](references/介面與字庫.md#影片中斷驗收)核對程序退出、晚到結果與重開。選音軌後另跑 `--asr`。
- **完成勾、即時雙語預覽或錄影**　先跑 `./scripts/check.sh --preview`。依[畫面與事件驗收](references/介面與字庫.md#站號與即時雙語預覽)核對兩種尺寸和同輪素材，再跑完整驗收。
- **更新、安裝器與背景程序**　先讀[更新卡住案例](references/回歸案例.md#更新卡住且只有終端機視窗)。進度留在字幕小隊視窗，不開終端機。每個等待都要有時間上限，或由看門狗依活動量判斷。改完跑 `./scripts/test-check.sh`、`cargo test --locked --offline --bin subtitle-crew update_install` 和 `./scripts/gui-repair-smoke.sh`。真正的 Windows 程序行為只有 Windows CI 能驗，未跑就列為未驗證。
- **測試、CI、Git 掛鉤**　讀 docs/版本管理.md 與驗收[每次改進的固定驗證](../../../docs/驗收.md#每次改進的固定驗證)。改驗收腳本先跑 `./scripts/test-check.sh`，再核對路徑保護、格式、非法參數及完整流程。保存輸出與退出碼，修正後從頭重跑。

改混合初翻或執行全片驗收時，依[同版實測與離線重驗](../../../docs/驗收.md#同版實測與離線重驗)查核建置紀錄、取消與交接、假成功和暫存快照。缺少版本證據或跨版本的結果只報離線重驗或分段補審，禁止併稱同版全片通過。

全片長任務依[背景執行與品質清單](../../../docs/驗收.md#背景執行與品質清單)用 `film_job.py` 啟動，重連先查狀態。用 `film_manifest.py` 分開報告執行、版本、重播、語意、評讀與終審。修改 OpenCC 先跑 `test_opencc_context_sensitive_conversion`，另以同一專案實際匯出比對前後差異，核對評讀文字與最終草稿相符。

## 發佈與功能導覽

路徑以儲存庫根目錄為準。表格的 `#` 後面是程式符號。

| 工作 | 入口 |
| --- | --- |
| 語音辨識、可用顯存與裝置提示 | `scripts/cohere_infer.py` 的 select_gpu 檢查顯存，`src/asr.rs#recognize` 處理備用裝置，`src/gui_files.rs#audio_import_page` 顯示實際進度 |
| 逐句信心、待確認和全文匯出 | `scripts/cohere_infer.py` `src/transcript.rs#Transcript` |
| 語意檢查、人工確認與回放 | `src/transcript_semantic.rs#check` `src/transcript_work.rs#confirm_transcript` `src/transcript_work.rs#translate_transcript` `src/gui_transcript.rs` `src/recovery.rs#save_now` |
| 擷取所選音軌 | `src/video.rs#audio_command` |
| 首頁讀檔與工站同步 | `src/gui_journey.rs#FileLoading` `src/gui_flow.rs#crew_sidebar` `scripts/gui-journey-smoke.sh` |
| 七站狀態、角色與進度卡 | `src/gui_studio.rs#studio_display` → `src/gui_journey.rs#journey_render` → `src/gui_flow.rs#crew_sidebar`、`src/gui_flow.rs#relay_view` → `src/gui_cat.rs#relay_strip`、`src/gui_cat.rs#progress_card` |
| 選軌與語音進度介面 | `src/gui_files.rs#audio_import_page` |
| 補充背景與分批示例 | `src/gui_film.rs#film_editor_page` → `src/gui_film.rs#submit_film`，背景取自 `src/film.rs#context` 與 `src/model.rs#context_summary` |
| 匯出完成與再編輯 | `src/gui_journey.rs#current_export` → `src/gui_completion.rs#completion_banner`、`src/gui_completion.rs#completion_summary`、`src/gui_flow.rs#flow_strip`、`src/gui_flow.rs#crew_sidebar` |
| 各站字幕下載 | `src/gui_flow.rs#relay_view` → `src/gui_flow/download.rs#stage_downloads`、`src/gui_flow/copies.rs#observe` |
| 工站說明與下載確認 | `src/gui_flow.rs#crew_sidebar`、`src/gui_flow/download.rs#download_overlay`、`src/gui_flow/download.rs#save_download`、`scripts/gui-repair-smoke.sh` |
| 翻譯總耗時 | `src/main.rs#TranslationTime`、`src/main.rs#start_translation_clock`、`src/main.rs#cancel_job`、`src/gui_timer.rs#timer`、`src/gui_pages.rs#journey_working`、`src/gui_journey.rs#journey_done`、`src/gui_flow.rs#flow_strip` |
| 模型參數與請求 | `src/model.rs#ModelTuning` `src/provider.rs#complete_with_tuning` |
| 本機模型按鈕與實機驗收 | `src/film.rs#local_model_at` `scripts/check-model-buttons.py` `scripts/test-local-model.sh` |
| 模型設定介面與儲存 | `src/gui_settings.rs#model_controls` `src/gui_edit.rs#save_editor` |
| Windows 封裝與原生驗收 | `scripts/windows/Build.ps1` `scripts/windows/Verify.ps1` |
| Linux 封裝與安裝驗收 | `scripts/linux/build.sh` `scripts/linux/deb-launch.sh` `scripts/linux/verify.sh` |
| 閃退救援和空間檢查 | `src/recovery.rs#autosave` `src/asr.rs#check_asr_space` |
| 多步復原和重做 | `src/gui_undo.rs#apply_history` `src/gui_edit.rs` |
| 雙方案試譯 | `src/gui_trial.rs#open_trial` `src/gui_trial.rs#run_sample` |
| ASS 與片段疊字 | `src/ass.rs#encode` `src/gui_ass.rs#ass_page` `src/gui_final_review.rs#formal_cues` `src/video.rs#Overlay` |
| 終審選擇題、合併與確認 | `src/gui_final_questions.rs#collect` `src/gui_final_questions.rs#answer_question` |
| 集中終審選軌回放 | `src/review_playback.rs#cue_window` `src/gui_final_review.rs` `src/video.rs` |
| 終審選擇題與優先抽查 | `src/gui_final_questions.rs` `src/gui_final_spots.rs#start_spot_check` `src/spot_check.rs#next_batch` |
| 優先抽查的前後句數與推理設定 | `src/spot_check.rs#context_for` `src/provider.rs#reread_plan` |
| 模型管理與裝置試算 | `src/gui_models.rs#model_page` `scripts/cohere_asr.py` `src/asr.rs#lock_cache` |
| 跨集改名預覽與備份 | `src/series.rs#scan` `src/gui_glossary.rs` `src/engine.rs#save_checked` |
| 自動更新與重啟 | `src/update.rs#check` `src/gui_update.rs#update_page` `src/gui_update.rs#download_update` `src/update_rate.rs#tick` `src/update_install.rs#Monitor` `scripts/windows/Install.ps1` `scripts/linux/update.sh` `scripts/windows/Update.ps1` |
| 發行兩個平台 | `scripts/release.sh` |
| 雙語預覽錄影與固定驗證 | `scripts/capture-ui.sh` `scripts/gui-preview.sh` `assets/cat/check_preview.py` `scripts/preview_report.py` `scripts/test_preview_report.py` |
| 七站主角首次出現與動作 | `src/gui_cat.rs#crew_smoke` `scripts/check_crew.py` `assets/cat/check_capture.py` |
| 影片擷取取消與重開 | `src/video.rs#run` `scripts/gui-smoke.sh` `scripts/gui-journey-smoke.sh` |
| 暫存素材完整性 | `.githooks/pre-commit` `scripts/test-hook.sh` |
| 分項與完整驗收 | `scripts/check.sh` `scripts/test-check.sh` |
| 手動操作真實視窗並截圖存證 | `.agents/skills/verify/SKILL.md` `.agents/skills/verify/scripts/verify.sh` |
| GPU 實機驗收報告 | `scripts/gpu-matrix.sh` |
| 程式碼索引檢查與更新 | `scripts/update-code-index.sh` |

分項指令見 [README 驗證](../../../README.md#驗證)。改介面腳本或等待方式時跑 `--slow`，每次重畫會多花 150 毫秒，搶在畫面前點擊的步驟會直接失敗。正式發佈先跑完整驗收。發佈入口用 `./scripts/release.sh v<版本>`，核對同一提交的 CI 與實際安裝包。失敗時修正問題後再發佈。測試導覽請執行 `./scripts/test-navigation.sh`。

### 聽寫與顯存驗收

- 改選卡、辨識進度或 CPU 提示時跑 `./scripts/check.sh --asr`。確認 `recognition-inputs.log` 為空，選軌前後的對話框紀錄一致。翻譯後直接存檔仍只按一次。改互動檢查先用 `./scripts/test-gui-assertions.sh` 驗證額外點擊、按鍵與彈窗都會失敗。
- 多卡測 `test_mixed_gpu_failures`，交換卡序重跑。只有每張卡都因顯存不足而無法使用，才顯示顯存提醒。混合錯誤用一般加速失敗提示，查不到容量仍要試算。不要操作其他模型服務來騰出顯存。
- 改實機報告先跑 `./scripts/test-gpu-matrix.sh`。已獲授權且現有顯存不足時，用 `./scripts/gpu-matrix.sh --low-vram "$bin" --report target/low-vram.md` 重跑，`$bin` 指向含 GPU 版 Python 的 bin 目錄。裝置、原因和耗時都要核對，實測與模擬分列。各平台指令與量測限制見[實機報告](../../../docs/介面驗收.md#聽寫實機報告)。

## 補翻導覽

| 要查的問題 | 從這裡開始 |
| --- | --- |
| 哪些錯誤會補翻、何時停止 | `src/engine.rs` 的 `flow_route`、`recoverable_translation_error` 和 `start_job`。批內重試另看 `translate_with_split` |
| 哪個事件決定畫面與操作 | `src/main.rs` 接收 `TranslationEvent`，`src/gui_flow.rs` 更新工站，`src/gui_studio.rs` 決定狀態，`src/gui_repair.rs` 顯示補翻清單、上下文與手改 |
| 補齊後何時送審 | 引擎自動補齊就接續。從清單補齊時，核對 `src/main.rs` 的 `repair_retry`、`repair_continue` 和 `src/gui_edit.rs` 的 `save_editor`。按「繼續審校」才送審 |
| 有爭議的句子列哪些譯法 | `src/engine.rs` 的 `GUIDE_OPTIONS` 產生，專案欄位 `translation_options` 保存，`src/gui_repair.rs` 的 `repair_choose` 採用、`repair_skip` 略過並直接接續審校 |
| 如何重現與排查 | 一次存檔漏存先跑 `./scripts/gui-repair-smoke.sh --replay smart_voting`，從進度檔匿名重播見下列回歸案例。 `examples/mock.rs` 控制回覆，`scripts/gui-repair-smoke.sh` 操作視窗，`scripts/gui-assertions.sh` 核對事件。看[回歸案例](references/回歸案例.md#未翻句與審校失敗同時出現) |

索引用 `./scripts/update-code-index.sh --check` 檢查。缺索引或來源過期時執行 `./scripts/update-code-index.sh`。本機已啟用 `.githooks` 時提交後會自動更新。索引根目錄與本庫不同時保留既有專案，圖上缺漏的呼叫直接查來源。

先跑 `cargo test --locked --offline --lib smart_retries_only_failed_cue_after_progress`，再跑 `./scripts/gui-repair-smoke.sh`。審查時確認自動處理不要求多按一次，停下來時有可行的選擇，補齊前後都保有原本的品質檢查。

## 改動與驗證

1. 列出受影響的設定、預設、舊專案、命令列、介面、重試、快取、寫回、匯出與測試。索引缺符號時直接查來源。實測呼叫鏈，不能只看編譯。
2. 先記錄錯誤、觸發條件、保護行為、適用範圍、基準與淘汰條件。用最小合成例重現，交付能抓到原錯誤的正例、反例、邊界測試、重跑命令和通過條件。每個新分支至少測一個反例。不得寫死測試片名、角色或句號碼。
3. 改流程、發現失敗或完成實跑時，同步更新技能對應規則與驗收文件。使用方式、預設或 Strata 改變時更新 README。列出觸發條件、必做與禁止事項、測試名稱、失敗處理和證據位置，缺項只列試驗。新證據推翻舊規則時一併修訂測試、原因和範圍。
4. 改動後重驗，失敗就暫停升級並保留原預設及失敗樣本。依 AGENTS.md 執行檢查，逐項核對格式、Clippy、寫回、一般與無介面測試、GUI 的退出碼，勿重複計數。交付前核對檔名與命令，執行 skill-creator 的 `scripts/quick_validate.py`。

## 字幕與桌面安全

- **原版混合初翻**　依[混合初翻驗收](../../../docs/驗收.md#混合初翻驗收)檢查安裝、切換、原版切批、取消、錯軸、拒收、續翻及審校。設定 `hybrid_draft` 缺欄預設關閉。原版處理數和已寫回數要分開顯示。不得將舊 SRT、預覽、模擬或舊專案補審當成本輪全片翻譯。實機同步記錄原版提交、啟動器與提示檔雜湊、實際詞表、端點及模型；不得讀取相鄰專案的環境檔。

- 保留 ID、時間碼、原文、順序與格式標記。鎖定列不得寫入。晚到結果先比版本或工作快照，取消後不得套用。提案通過和實際套用分開記錄。
- 專案保留草稿。OpenCC s2tw 只處理匯出副本的未鎖定文字，跳過標籤。字形變化不算語意修正。「只／隻」依驗收[確認詞庫與繁體匯出](../../../docs/譯文品質驗收.md#確認詞庫與繁體匯出)重播，分辨副詞與量詞，禁止全域替換。量詞、標記或鎖定列誤變時停用該規則，私存差異。
- **新工作**　依驗收[智慧審校新工作預設](../../../docs/驗收.md#智慧審校新工作預設)及 `new_gui_defaults_do_not_change_legacy_settings` 核對實際初譯模式和審校範圍。開啟舊進度時保留人工修改、鎖定和紀錄，審校結果失效時標示需要重審。桌面預設不得覆蓋舊進度、手選模式或命令列。另測停止與續翻。
- **影片**　依驗收[影片字幕語言](../../../docs/介面驗收.md#影片字幕語言)。詞表、初譯與重試只跟所選文字軌，不從片名或音軌推斷。選錯軌或取消改動原工作時停止交付。底欄或選軌改動要用雙軌合成影片在兩種尺寸展開，核對分隔線、收合與改選結果。
- **主視窗**　依驗收[主視窗確認與復原](../../../docs/介面驗收.md#主視窗確認與復原)。換檔和換軌都測儲存、捨棄與取消。核對短表單操作列緊接內容、長表單可捲且按鈕可用。查 `target/gui-runs/<輪次>/gui-smoke/dialogs.log`，只保留必要確認、憑證與選檔視窗。
- **名詞掃描卡住**　查 `target/gui-runs/<輪次>/gui-smoke/app.log`。保留模擬服務的 `Extract all people` 前綴，語言提示放在字幕資料前。核對 `source_language_prompt_preserves_subtitle_data_and_mock_prefix`、`advanced_presets_preserve_video_language_and_project_saves_it`，進階設定不可帶入片源語言。
- **智慧審校、事件、快取與並行**　依驗收[智慧審校與即時流程圖](../../../docs/介面驗收.md#智慧審校與即時流程圖)，分測預檢、分流與複核，比對模擬紀錄及畫面。鎖定列異動、過期寫回或失敗顯示完成均阻止交付。用專案外同版初稿做實機比較，覆蓋相同且無漏回才報速度。單片試跑不得當成三片雙評通過。

- **低風險分歧與盲審**　依[證據、上下文與盲審](references/單次終審.md#低風險分歧與盲審)驗原始分流、匯出後差異、逐項反證、抽樣與解盲。確認文字錯誤和需聲畫兩組各自列帳，歷史保留不得算新偵測。低風險不代表核准。模型不能決定放行。

## 畫面與模擬

- 改發聲精簡時按[連續發聲與長尾音](../../../docs/譯文品質驗收.md#連續發聲與長尾音)核對第三站、內建和混合初翻、原文保留、終審與雙格式輸出。只在同一字幕內精簡，保留鎖定譯文。

- 改審校訊息、終審入口或字幕格式時，依[終審入口與字幕格式回歸](../../../docs/終審驗收.md#終審入口與字幕格式回歸)核對人工疑點、技術錯誤、空譯保護與 SRT、ASS 實際疊字。

- **審校失敗與計數**　少數句子反覆審不出但服務正常時，自動標記並移交集中終審，不可停下來要使用者按鈕。服務中斷、額度用完或失敗超過 5% 時，左欄才顯示「接續審校」，右欄停在第四站。新增任何停下來等使用者的地方，先確認程式真的無法自行接續，再於前面寫 `// stop: 原因`，`test-check.sh` 會擋下漏寫。自動執行與續跑共用 `src/engine.rs#retry_failed_reviews` 和 `src/engine.rs#defer_failed_reviews`。語意待確認送集中終審，不反覆送模型。重開舊進度、取消和部分成功都要驗。單句成功不能解除全片續審。待確認按句數，終審另計問題項數。依[同步驗收](../../../docs/驗收.md#每次改版核對翻譯流程)核對兩個數字的來源。
- **量詞搭配**　初譯和審校提示詞提醒台灣用法。固定規則 `semantic_classifier` 只供人工核對，不觸發縮寫或重譯。改動時重播[量詞反例](references/回歸案例.md#量詞與團體名詞)，同步逐句提示和終審。

- **每次改介面必驗**　依[動態內容防遮擋](../../../docs/終審驗收.md#動態內容防遮擋)，對所有受影響的畫面測試訊息增減、長字串及小視窗。必須能讀到末行，並能操作相鄰按鈕。
- **各站必須揭露做法**　「提示詞」與引擎共用實際指令片段，隱去使用者資料。「固定檢查」說明確定性規則、失敗後果與人工判斷範圍。更新提示詞、分流或門檻時，同步核對七站、逐句試算與測試。禁止把模型回答或預覽當成確定性驗收結果。

- 引導頁以 A「全程路線」為主，B「逐句對照」和 C「批次紀錄」只供查看。依[三種檢視](references/介面與字庫.md#三種檢視)和驗收[七畫面引導與工作台切換](../../../docs/介面驗收.md#七畫面引導與工作台切換)測試。左欄保留小隊和操作，維持暖底、深棕字與磚紅主按鈕。引導和工作台須同輪通過。按鈕移動時對照點擊區與事件，不因超時刪斷言。核對時間碼、譯文、原檔雜湊及匯出事件。
- **操作手冊**　按鈕名稱、步驟或畫面有變時，同次更新 [docs/操作手冊.md](../../../docs/操作手冊.md) 和 `docs/screenshots/manual/`。截圖用[實窗驗證技能](../verify/SKILL.md)或本輪完整驗收的合成畫面，逐張打開看。匯出後的訊息會顯示存檔路徑，露出家目錄或帳號的截圖不得採用。角色還沒載入、有黑邊的要重拍或裁切。手冊要註明截圖用模擬翻譯。
- 圖集依驗收[字幕工作小隊](../../../docs/介面驗收.md#字幕工作小隊)檢查光圈、接縫和步驟。圖示由 assets/logo.svg 等比置中輸出透明 512×512 的 assets/logo.png，重建後檢查頂欄與桌面啟動。README 只用本輪完整驗收的合成畫面，先核對首頁、設定、翻譯、校對與工作台及「字幕小隊」標題。
- 改模擬等待時重跑 `synthetic_run_resumes_and_rejects_changed_input`、`v11_interrupted_scan_resumes_and_exports_complete_report` 和完整 GUI。中斷前保留延遲，確認子程序未成功結束後才在個別暫存目錄建立 SUBTRANS_MOCK_FAST_FILE 指定檔，下次中斷前移除。禁止全域加速。核對故事進度、截圖和完成事件。中斷桌面驗收時確認 xvfb-run 暫存檔在該次 SMOKE_TMP 內且不殘留 Xauthority。

## 真實驗收與評分

1. 按 benchmarks/README.md 固定字幕、樣本、模型、完整提示、輸入、批次、程式版本及評分規則。新一輪執行 `scripts/benchmark.py guard`，留退出碼和停止原因。先跑離線反例，獲授權再跑最小受影響批次。
2. 依[全片試跑](../../../docs/自動驗收.md#智慧審校全片試跑)核對 SRT 雜湊與本機模型，在新建限權目錄掃描、確認詞表、初譯、審校與離線重播。取消掃描不可視為空字庫，待確認詞不可全數預設核准。
3. 依[盲審驗收](../../../docs/終審驗收.md#證據核對與分層盲審)核對 `review_v11` 和 `smart.json` 的分流、失敗與提案。中斷保留成功項，勿重送全片。影響輸出的改動另用乾淨目錄。相依輸入、上下文、詞表、參數、完整提示、模型和程式雜湊全同才能沿用上游，否則重算受影響下游。快取不算獨立重複。
4. 逐版比對原文、初譯、OpenCC 與額外校訂的編號、時間碼、空白、鎖定、專名及換行。分列提案、通過、待確認與未掃項。只讀字幕須註明未核影音。固定提案重播才比較通過率，不用不同初譯的候選數推論全片正確率。
5. 同批匿名盲評，隱藏通過資訊。同題同上下文的相同譯文須同分，禁止跨輪沿用舊分。來源、評審、評次、樣本或規則不同不得互排。保留原始分數、低分、明顯退步、各次失敗、耗時與不確定性。
6. 正式合格須滿足原定三片、雙評、技術檢查和退步率。小樣本只定位問題。早停不代表已知全分、未測片失敗或等比例節省 GPU 時間。假設不算實測，不得重選題目或自動切換預設。
7. 交付前核對 SHA256SUMS 和壓縮檔完整性，排除金鑰、暫存目錄、原始路徑與無關資料。
