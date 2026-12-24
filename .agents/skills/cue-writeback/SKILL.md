---
name: cue-writeback
description: 修改字幕寫回、鎖定、版本號、編輯歷史或專案存讀時，用有界狀態搜尋檢查晚到結果與存檔相容性。
---

# 字幕寫回

舊結果不能覆蓋後來的編輯。接受新譯文後，使用者也必須能重新開啟儲存的專案。違反前者會改掉已校好的字幕，違反後者會讓整份專案無法開啟。

## 執行

從 subtitle-crew 根目錄執行 `bash .agents/skills/cue-writeback/run.sh`。驗證環境使用 rustc 1.100.1（20ddd0171）、Cargo.lock 和離線套件快取。首次若缺套件可先執行 `cargo fetch --locked`。腳本複製目前工作目錄下的正式原始碼至暫存目錄，無需模型或 GUI。若建置失敗，先解決工具或相依性問題，不能記為性質失敗。

只排查晚到結果時可加 `--bounded-only`。此選項略過版本上限，交付時請重跑完整命令。scripts/check.sh 與無介面 CI 都會執行完整驗證。

## 判讀

- 先讀 verifier.rs 的 bounded。以兩句不同版本的字幕為起點，按廣度優先探索最多五步。每句只保留一份最近的請求快照，可重送。檢查準駁、版本、其他字幕及編輯歷史。拒絕後專案必須保持原狀。改回相同文字也算編輯。
- 一步寫回對應 src/engine.rs 的 apply_translation 持有獨占可變參照的區間。start_translation 在取得專案鎖後用請求時的版本呼叫它。鎖定使用 engine::toggle_lock，與 apply_translation 都由 next_version 限制版本。匯入配對 src/srt.rs 的 pair_translation 另有單元測試，不在五步模型內。資料欄位見 src/model.rs 的 Cue、Project、Edit。
- 遇到反例先按輸出順序重放，逐步對照編號、請求版本、當前版本、鎖定與歷史。若實際呼叫能產生同一序列且違反承諾，保留失敗與最短路徑。若介面、事件切分或輸入前提不同，先記錄差異再修正模型。蓄意改規格時同步更新預期結果和破壞測試，再跑完整命令。
- boundary_reload 直接呼叫 src/engine.rs 的 save、load 和 apply_translation。版本 18446744073709551614 可載入，但寫回及切換鎖定必須拒絕且不改動專案。penultimate_reload 驗證低一個版本仍可寫回並成功重載。舊版會寫到無法重載的上限，見 mutations.md 的重現紀錄。
- 不涵蓋實際排程、取消訊號與鎖之間的競爭、復原整個專案、不同專案間的切換、任意長度的事件序列、磁碟故障或譯文語意。

破壞測試與最短反例見 [mutations.md](mutations.md)。未取得快照就回傳時，模型使用版本 0 代表無效請求。初始版本分別為 1 和 3。normal_reload 另確認普通版本寫回後可以讀取。

第五版的 stage_v5 在專案副本逐條呼叫 apply_translation，整組成功才替換專案。上面的搜尋只驗證單次寫入。整組回滾、遠距上下文過期與重審決策另由 GUI 單元測試驗證。

## 同步紀錄

2026-12-20 核對時儲存庫尚無第一筆提交，沒有可填的 HEAD。執行 `sha256sum src/{engine,main,model}.rs` 比對下列基準，任何差異都要重看上述對應關係。

```
3791f7b595efce7dd0fed30d00d6f51928cee570418e2e9bd11c389741492e16  src/engine.rs
336013ee0cd2993e5ecef83700ae3616c6670b1b5a5600d8f6e6ffe01719ce6b  src/main.rs
d0a59f71ad23cdc89af340d6deacb6048fe89d74492d7996fd3d8059f2d32562  src/model.rs
```

首次提交後，確認涵蓋檔案與提交內容一致、模型仍符合程式，並在副本分別移除版本與鎖定檢查、破壞歷史及重載，確認各自失敗，恢復後再重跑。完成後才以 git rev-parse HEAD 記錄同步提交。日後執行 /maintain-formal-verification-skill 依相同步驟更新。
