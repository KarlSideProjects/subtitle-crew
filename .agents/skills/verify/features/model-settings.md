# 模型設定

使用者在設定頁按一下就能接上本機模型。連不上時，旁邊會說明原因，並保留原本的模型。

## Sub-features

- `local-connect` 接上本機模型。
- `local-error` 顯示離線、載入中、沒有模型或有多個模型。
- `settings-return` 返回原本的頁面。

## How to get to it (user POV)

- 任何引導頁右上角的「翻譯設定」。

## Driving it with verify.sh

Preconditions: 停在首頁，或已開好檔案。

- **開啟設定。** `$v click 1130 32`、`$v wait 'SMOKE_JOURNEY_SETTINGS open'`、`$v shot settings`。標題是「翻譯與審校」。
- **連線失敗。** `$v mock models offline`、`$v click 430 342`、`$v wait SMOKE_LOCAL_FAILED`、`$v shot offline`。顯示「無法連上本機模型服務」，目前模型仍是 `mock`。
- **連線成功。** `$v mock models success`、`$v click 430 342`、`$v wait SMOKE_LOCAL_SUCCESS`、`$v shot local`。目前模型變成 `mock-alt`。
- **返回。** `$v click 1120 32`、`$v wait 'SMOKE_JOURNEY_SETTINGS close'`、`$v shot back`。回到原本頁面。

## Gotchas

- 模型網址由測試環境指定，這裡不能證明正式版的預設網址。真的本機模型用 `./scripts/test-local-model.sh`，要先取得使用者同意。
- 金鑰視窗不在這份流程裡。不要輸入真的金鑰。
