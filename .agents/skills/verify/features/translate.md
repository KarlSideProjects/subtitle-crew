# 全片翻譯

使用者按一次按鈕，小隊依序整理名詞、初譯、審校和檢查。途中可以取消，已完成的部分會保留。

## Sub-features

- `translate-run` 從開始走到「翻譯完成，準備終審」。
- `translate-working` 處理中顯示目前站點、進度和雙語預覽。
- `translate-cancel` 取消後保留進度，並可繼續。

## How to get to it (user POV)

- 開檔後按「開始全片翻譯」。
- 取消後按「繼續補翻剩餘 N 句」。
- 工作台上方的翻譯按鈕。

## Driving it with verify.sh

Preconditions: 已照[開啟檔案](open-file.md)開好 `sample.srt`。

- **開始。** `$v click 200 590`、`$v wait SMOKE_TRANSLATION_STARTED`、`$v mock pause`、`$v shot working`。左側是「正在初譯」，右側第 3 站「進行中」。
- **取消。** `$v click 170 495`、`$v mock resume`、`$v wait SMOKE_TRANSLATION_FINISHED`、`$v shot stopped`。顯示「已取消，進度已保留」和「繼續補翻剩餘 3 句」。
- **繼續到完成。** `$v mock smart`、`$v mock fast`、`$v click 200 473`、`$v wait 'SMOKE_JOURNEY done'`、`$v shot done`。顯示「翻譯完成，準備終審」和「3 句已翻譯」。

## Gotchas

- 要拍處理中的畫面，等到 `SMOKE_TRANSLATION_STARTED` 再 `mock pause`。太早暫停會卡在整理名詞。
- `mock pause` 後記得 `mock resume`，不然會等到逾時。
- 換站後角色圖要一點時間載入，卡片可能暫時空白。重拍一次仍空白才算問題。
- 不開 `mock smart` 時審校沒有候選，終審畫面會不同。
