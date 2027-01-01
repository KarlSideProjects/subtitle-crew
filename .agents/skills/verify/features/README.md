# 字幕小隊功能地圖

操作前先讀這頁，再打開對應的功能檔照做。

## Baseline preconditions

- `$v launch` 顯示「就緒」，`$v doctor` 四項都通過。
- 視窗是 1200×760，停在首頁「今天想處理哪個檔案？」。
- 只操作自己啟動的實例。使用者的視窗和真實字幕都不碰。

## Driving conventions

- `$v` 是 `.agents/skills/verify/scripts/verify.sh`，`$R` 是 `target/verify/<名稱>/current`。
- 每份流程從剛啟動的首頁開始，除非該檔另有說明。
- 不同功能可以用不同的 `VERIFY_NAME` 同時走。

## Proof and skip reporting

- 依[存證方式](../SKILL.md#evidence)附上前後截圖、`actions.log` 和存檔核對結果。
- 走不到的入口要寫出試過的指令和卡住的原因。不能拿另一個入口的結果代替。

## Feature entry contract

每個功能檔以標題和一段說明開頭，接著是四節：`Sub-features`、`How to get to it (user POV)`、`Driving it with verify.sh`、`Gotchas`。只寫使用者路線、座標、事件和看得到的結果。

## Features

- [開啟檔案](open-file.md)：選字幕或影片、取消選檔、壞檔提示。
- [全片翻譯](translate.md)：開始、處理中、取消並保留進度、完成。
- [終審與匯出](review-export.md)：修改、通過、匯出 SRT、儲存並重開進度。
- [模型設定](model-settings.md)：連接本機模型，以及失敗提示。

以下功能還沒有手動流程，先用自動驗收：

- 選音軌聽寫與逐字稿校對：`./scripts/check.sh --asr`
- 讀取影片途中取消：`./scripts/check.sh --loading`
- 雙語即時預覽：`./scripts/check.sh --preview`
- 補翻清單：`./scripts/gui-repair-smoke.sh`
- 盲審與混合初翻：`./scripts/gui-blind-smoke.sh`、`./scripts/gui-hybrid-smoke.sh`
- ASS 樣式、跨集譯名、試譯、AI 模型管理、自動更新的入口，見[發佈與功能導覽](../../subtitle-crew-dev/SKILL.md#發佈與功能導覽)
