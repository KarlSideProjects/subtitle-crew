---
name: verify
description: 啟動字幕小隊桌面視窗，像使用者一樣點選、輸入並截圖存證。改了介面或翻譯流程、要重現畫面問題、或要證明功能在真的視窗裡可用時使用。
---

# 驗證字幕小隊

`verify.sh` 會開一個看不見的獨立視窗，配上合成字幕和本機模擬模型。它是用來探索和存證的單次操作。固定迴歸仍跑 `./scripts/check.sh`。

以下指令都從儲存庫根目錄執行。先設 `v=.agents/skills/verify/scripts/verify.sh`。

## Launch

預設實例是 `default`。要並行操作，在不同終端機先各自設定名稱，例如 `export VERIFY_NAME=review`，再依序執行下列指令。

```bash
$v launch
R=target/verify/${VERIFY_NAME:-default}/current
```

印出 `就緒：<證據目錄>` 才算啟動完成。此時首頁已畫好，可以點選。原始碼有改時會先編譯，第一次可能要幾分鐘。

各實例的螢幕、模型、連接埠和暫存目錄都分開。同名實例還在執行時，`launch` 會拒絕啟動。沒有關閉的實例兩小時後自動結束。

## Doctor

```bash
$v doctor
```

四項都要「通過」才繼續。「程式與目前原始碼相同」失敗，代表改過程式但還在操作舊版，請 `stop` 後重新 `launch`。

## Drive

先在[功能地圖](features/README.md)找到對應功能，照該檔的步驟操作。

這個介面沒有可查詢的元件名稱，只能用座標。座標以視窗左上角為原點，地圖上的值適用 1200×760。畫面改過或換了尺寸，先 `shot` 再看圖量座標。

```bash
$v click 200 538              # 點選，第三個參數可指定滑鼠鍵（5 為往下捲）
$v key ctrl+Return            # 按鍵，可一次給多個
$v type 'Edited line'         # 輸入文字
$v wait 'SMOKE_JOURNEY ready' # 等上一個動作之後出現的事件，預設 40 秒
$v shot ready                 # 存成 <證據目錄>/ready.png
$v size 980 660               # 改視窗尺寸
```

`click`、`key`、`type` 會等畫面重畫完才返回，並列出這個動作引發的事件。用 `wait` 等後續事件，不用 `sleep`。等待上限可用 `VERIFY_TIMEOUT=<秒>` 調整。

系統對話框由腳本代答：

```bash
$v pick "$R/sample.srt"        # 下次「選檔」會選它，預設是三句的 sample.srt
$v answer cancel      # 之後的對話框一律取消，包括輸入金鑰
$v answer             # 恢復正常回答。存檔對話框會存進 <證據目錄>/out/
$v answer 捨棄變更    # 回答詢問視窗的指定按鈕，用完要再執行 $v answer
```

模擬模型可以控制：

```bash
$v mock pause         # 停住模型，方便拍「處理中」的畫面
$v mock resume
$v mock smart         # 讓審校提出候選
$v mock fast          # 取消每次回覆的兩秒延遲
$v mock models offline # 本機模型狀態：offline、loading、empty、multiple、slow、success
```

另有 `$v events`（列出出現過的事件，每種一次）和 `$v clipboard`。

## Evidence

證據在 `target/verify/<名稱>/run.*/`，`current` 指向最近一次。內容有截圖、`actions.log`（做過的動作）、`app.log`（完整事件）、`dialogs.log`（開過的對話框）和 `out/`（經對話框存出的檔案）。

- 用滑鼠和鍵盤走使用者的路線。事件只用來判斷時機，不能取代畫面。
- 動作前後各拍一張，並真的打開截圖看。
- 讀取實際存檔，核對文字和時間軸。對話框存到 `$R/out/`，一鍵存檔則在來源旁，例如 `$R/sample.zh-TW.srt`。
- 改介面時，1200×760 和 980×660 都要拍。
- 模擬模型只證明流程，報告要寫明「翻譯品質未驗」。

## Cleanup

```bash
$v stop
ls "$R/"
```

只會關閉同名實例，並刪除它的暫存目錄。證據會留下。操作失敗後也要 `stop`。若顯示「測試暫存目錄未能清除」，把該路徑寫進回報。

## Helpers

`scripts/verify.sh` 是唯一的工具，不加參數執行會列出用法。它共用 `scripts/gui-probe.sh` 的畫面同步。

地圖與畫面不符時，用 `/maintain-verification-skill` 更新。
