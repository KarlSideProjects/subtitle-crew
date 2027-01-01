# 終審與匯出

終審只列有疑點的句子。使用者點選要用的譯文，或直接匯出。也能存下進度，之後再開。

## Sub-features

- `review-pick` 點 AI 建議換過去，點綠色就是確認。
- `review-edit` 自己改一句，存檔後算已確認。
- `review-key` 用鍵盤確認並跳題。
- `review-spot` 看背景重讀後列出的可疑句子，選看。
- `export-srt` 正式匯出，可帶著未確認的句子。
- `project-save` 儲存進度，並從檔案重開。

## How to get to it (user POV)

- 翻譯完成後直接按「一鍵存 SRT」，想先看疑點再按「進入集中終審」。
- 點綠色譯文或按鍵盤 `P` 確認，點另一句就換過去。
- 匯出按鈕固定在終審頁右下角，「儲存進度」在左下角。
- 首頁或上方選單的「開啟進度」。

## Driving it with verify.sh

Preconditions: 已照[全片翻譯](translate.md)開啟 `mock smart` 並走到完成。

- **直接存檔。** 獨立一輪，在完成頁按 `$v click 334 505`，等 `$v wait SMOKE_PASSED_EXPORT`。核對 `$R/sample.zh-TW.srt`、未確認句數與原始時間碼，確認 dialogs.log 沒有新增選檔紀錄，沒有進入終審。工作台按鈕在標誌旁，兩種尺寸都可按 `$v click 240 52`。
- **進入終審。** `$v click 200 580`、`$v wait SMOKE_FINAL_REVIEW`、`$v shot review`。顯示「3 句想請你看看」，每題左邊是綠色的目前譯文，右邊是 AI 建議。
- **改用 AI 建議。** `$v click 880 350`、`$v wait 'SMOKE_FINAL_ANSWER 1 Ai'`、`$v shot picked`。綠色移到右邊，第 1 句變成「已確認」。
- **自己改第二句。** `$v click 1043 425`、`$v key ctrl+a`、`$v type 'Edited line'`、`$v key ctrl+Return`、`$v wait 'SMOKE_INLINE_SAVED edit'`、`$v shot edited`。多出「你改的」一格，右下角剩 1 句未確認。
- **帶著未確認匯出。** `$v click 1086 730`、`$v wait SMOKE_PASSED_EXPORT`、`$v shot exported`、`cat $R/out/sample.zh-TW.srt`。訊息寫「其中 1 句未確認」，第 6 站不打勾。三句依序是 `模擬翻譯 0。`、`Edited line`、`模擬翻譯 2`，時間與 `$R/sample.srt` 相同。
- **確認最後一句。** `$v key p` 跳到第 3 題，再 `$v key p`、`$v wait 'SMOKE_FINAL_ANSWER 3 Keep'`、`$v shot answered`。顯示「3 句都確認好了」，按鈕改成「正式匯出 SRT」。
- **同名檔保護。** `$v click 1110 730`、`$v shot again`。顯示「已有同名檔案，請換個檔名再存」，原檔不變。
- **儲存進度。** `$v click 250 731`、`$v wait 'SMOKE_SAVED save'`。`$R/out/儲存專案.json` 存在。
- **重開進度。** 先用 `saved=$(realpath "$R/out/儲存專案.json")` 記下實際路徑，避免重啟後 `current` 改指新目錄。執行 `$v stop`、`$v launch`，再 `$v pick "$saved"`、`$v click 980 32`、`$v wait SMOKE_FILE_LOADED`、`$v shot reopened`。三題都確認後儲存才會顯示「疑點都確認好了」和「沒有未確認的句子」。若還有未確認的題目，重開後要保留待確認數。
- **優先抽查。** 另開沒有疑點的一輪，步驟同全片翻譯，但不下 `mock smart`。進終審後 `$v wait SMOKE_SPOT_DONE`、`$v click 175 153`、`$v shot spots`。列出第 3 句「語意可能有誤」並標「選看」，「想請你看」仍是 0，可直接匯出。第 1 句只挑語氣，收在下面，`$v click 1140 493` 展開、`$v click 1140 433` 收合。要看執行中與暫停，先 `$v mock pause` 再進終審，按 `$v click 1140 249` 暫停。

## Gotchas

- 一次只按一下 `P`。長按或 50 毫秒內連按會被程式刻意忽略。已確認的題目按 `P` 只換題。
- 選過或改過的題目會多出「取消確認」，「自己改」和「看前後句」跟著左移。先截圖再點。
- 「儲存專案」對話框沒有預設檔名，所以由腳本用標題命名。正式版由使用者自己輸入。
- 「開啟資料夾」不會開啟真的檔案管理員，只記在 `dialogs.log`。
- 測試版關閉了閃退救援，這裡不能證明自動備份。
