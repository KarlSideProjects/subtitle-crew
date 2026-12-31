# 終審與匯出

使用者逐句修改或接受譯文，全部通過後匯出 SRT。也能存下進度，之後再開。

## Sub-features

- `review-edit` 修改一句，存檔後自動通過。
- `review-pass` 接受譯文並跳到下一句。
- `export-srt` 全部通過後正式匯出。
- `project-save` 儲存進度，並從檔案重開。

## How to get to it (user POV)

- 翻譯完成後按「進入集中終審」。
- 接受譯文可按「Pass・接受譯文」或鍵盤 `P`。
- 終審頁下方有「儲存進度」，全部通過前還有「另存草稿」。
- 首頁或上方選單的「開啟進度」。

## Driving it with verify.sh

Preconditions: 已照[全片翻譯](translate.md)開啟 `mock smart` 並走到完成。

- **進入終審。** `$v click 200 580`、`$v wait SMOKE_FINAL_REVIEW`、`$v shot review`。清單有 3 句，都標「待審」。
- **修改第一句。** `$v click 639 619`、`$v key ctrl+a`、`$v type 'Edited line'`、`$v shot typed`、`$v key ctrl+Return`、`$v wait 'SMOKE_INLINE_SAVED edit'`、`$v shot edited`。第一句自動通過，顯示「已審 1 / 3 句」。
- **接受其餘兩句。** `$v key p`、`$v wait 'SMOKE_FINAL_PASS 2 true'`、`$v key p`、`$v wait 'SMOKE_FINAL_PASS 3 true'`、`$v shot passed`。顯示「3 句譯文已全部通過」。
- **匯出。** `$v click 90 299`、`$v wait SMOKE_PASSED_EXPORT`、`cat $R/out/sample.zh-TW.srt`。第一句是 `Edited line`，三句時間與 `$R/sample.srt` 相同。
- **儲存進度。** `$v click 235 736`、`$v wait 'SMOKE_SAVED save'`。`$R/out/儲存專案.json` 存在。
- **重開進度。** `$v stop`、`$v launch`，再 `$v pick <上一次證據目錄>/out/儲存專案.json`、`$v click 980 32`、`$v wait SMOKE_FILE_LOADED`、`$v shot reopened`。修改過的內容和通過數都還在。

## Gotchas

- 一次只按一下 `P`。長按或 50 毫秒內連按會被程式刻意忽略，避免誤通過沒讀的字幕。
- 「Pass」和「修改譯文」相鄰。點 540,621 會變成接受譯文。
- 「儲存專案」對話框沒有預設檔名，所以由腳本用標題命名。正式版由使用者自己輸入。
- 「開啟資料夾」不會開啟真的檔案管理員，只記在 `dialogs.log`。
- 測試版關閉了閃退救援，這裡不能證明自動備份。
