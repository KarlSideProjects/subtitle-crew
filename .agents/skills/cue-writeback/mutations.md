# 故障注入證據

以下結果使用最終版 `verifier.rs`，在 `mktemp` 產生的獨立副本中執行；複製 `Cargo.toml`、`Cargo.lock`、`src/`，並將驗證器放到 `tests/cue_writeback.rs`。每次只修改副本的 `src/engine.rs`，下一次先恢復原檔。共用獨立快取 `CARGO_TARGET_DIR=$PWD/target/cue-writeback`。測試命令在副本目錄執行：

```sh
cargo test --locked --offline --no-default-features --test cue_writeback bounded -- --nocapture
cargo test --locked --offline --no-default-features --test cue_writeback normal_reload -- --nocapture
```

| 注入 | 修改 | 實際檢出 |
| --- | --- | --- |
| 版本 | 將 `cue.version == version` 換成 `true` | `bounded`：`apply id=1 version=0 text="translated"`，准駁不符，長度 1。 |
| 鎖定 | 移除 `!cue.locked && ` | `bounded`：`toggle lock 1` → `apply id=1 version=2 text="manual"`，准駁不符，長度 2。 |
| 歷史 | 將 `project.history.push(crate::model::Edit {...})` 改成建立未使用的 `Edit` | `bounded`：`apply id=1 version=1 text="manual"`，專案內容不符，長度 1。 |
| 載入清空歷史 | 將 `Ok(project)` 改為 `project.history.clear()` 後回傳 | `normal_reload`：版本 1 載入後寫回、儲存，再載入時歷史遺失，完整內容比對失敗。 |
| 正常重載 | 將載入條件 `cue.version == u64::MAX` 改為 `cue.version >= 2` | `normal_reload`：版本 1 的句子寫回成版本 2，存檔後載入失敗。 |

一般界限使用廣度優先，表中的路徑是該事件集合內首次檢出的最短路徑。正常重載是單獨的固定案例。五次均以最終驗證器實際測試失敗檢出。恢復原始 `engine.rs` 後重跑 `bounded`，通過，深度 5、8738 個狀態、18502 次轉移。以上未改動產品原始碼。

更新版本上限後，在獨立暫存副本將 `next_version` 的 `< u64::MAX` 改成 `<= u64::MAX`，執行 `boundary_reload` 時確實因錯誤接受 MAX-1 寫入而失敗。還原副本後，四項有界驗證均通過，涵蓋 MAX-1 寫入及鎖定拒絕、原專案不變與重開，以及 MAX-2 正常遞增後重開。

## 首次提交前的基準

2026-12-20 使用 rustc 1.100.1（20ddd0171），當時尚無 HEAD。以下為歷史紀錄，不能證明目前提交已同步。從根目錄以 `sha256sum src/{engine,main,model}.rs` 比對。

```
3791f7b595efce7dd0fed30d00d6f51928cee570418e2e9bd11c389741492e16  src/engine.rs
336013ee0cd2993e5ecef83700ae3616c6670b1b5a5600d8f6e6ffe01719ce6b  src/main.rs
d0a59f71ad23cdc89af340d6deacb6048fe89d74492d7996fd3d8059f2d32562  src/model.rs
```
