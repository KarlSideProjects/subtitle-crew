---
name: cue-writeback
description: 修改字幕寫回、鎖定、版本號、編輯歷史或專案存讀時，用有界狀態搜尋檢查晚到結果與存檔相容性。
---

# 字幕寫回

舊結果不得覆蓋後來的編輯。成功寫回的專案必須能儲存再開。

## 執行

從根目錄跑 `bash .agents/skills/cue-writeback/run.sh`。腳本在暫存副本用 Cargo.lock 和離線快取驗證，不需模型或 GUI。缺套件先跑 `cargo fetch --locked`。建置失敗要先排查工具與相依性，不能判定寫回錯誤。

只查晚到結果可加 `--bounded-only`，仍會跑普通重載，但略過兩個版本邊界。交付前須跑完整驗證，`./scripts/check.sh` 已包含。

## 判讀

先對照 [verifier.rs](verifier.rs) 與 src/engine.rs。

- `bounded` 用兩句字幕做五步廣度優先搜尋，快照可重送。核對準駁、版本、其他句與歷史。拒絕不改專案，改回相同文字也算編輯。初始狀態與無效快照值見驗證器。
- 一步寫回對應 `apply_translation` 獨占專案的區間。確認 `start_translation` 取得鎖後傳入請求版本，寫回和 `toggle_lock` 都遵守 `next_version`。
- `normal_reload` 驗證普通重載。`boundary_reload` 驗證 u64::MAX−1 可讀，拒絕寫回及切換鎖定且原案不變。`penultimate_reload` 驗證再低一版仍可遞增並重載。
- 搜尋只驗單次寫入。匯入配對另看 src/srt.rs 的 `pair_translation`。上下文過期及續審決策另查[續跑與取消案例](../subtitle-crew-dev/references/回歸案例.md#未翻句與審校失敗同時出現)。不要外推到實際排程、取消與鎖的競爭、專案復原或切換、任意長度事件、磁碟故障或譯文語意。

## 反例與同步

依輸出順序重放編號、請求版本、當前版本、鎖定和歷史。若實作可重現，保存失敗與最短路徑。若介面、事件切分或輸入前提不同，先記差異再修模型。改規格須同步更新預期與[故障注入](mutations.md)，重跑完整驗證。

src/engine.rs、src/main.rs 或 src/model.rs 與[舊基準](mutations.md#首次提交前的基準)不同時，重核模型與實作。依 `/maintain-formal-verification-skill` 在獨立副本逐一破壞版本、鎖定、歷史與重載。各反例確實被抓到、還原後全數通過，且涵蓋檔案與提交一致，才用 `git rev-parse HEAD` 記錄同步提交。不可只更新雜湊。
