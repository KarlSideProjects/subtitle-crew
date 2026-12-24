# 離線評測範例

下列命令只建立合成資料，從儲存庫根目錄執行。真實字幕和結果請留在版本控制之外。

```sh
DIR=$(mktemp -d)
PY=python3
printf '1\n00:00:00,000 --> 00:00:01,000\nHello??\n' > "$DIR/example.srt"
printf '%s\n' '{"ids":[1],"frozen":true,"disputes_resolved":true,"reviews":[[],[]]}' > "$DIR/sample.json"
"$PY" -B scripts/benchmark.py preflight "$DIR/example.srt" --sample "$DIR/sample.json"
printf '%s\n' '{"budget_limit":10,"budget_used":3,"direction":"prompt","history":[],"new_obvious_regressions":0,"gate":{"ids":[1],"reviews":[[],[]],"frozen":true,"disputes_resolved":true}}' > "$DIR/guard.json"
"$PY" -B scripts/benchmark.py guard "$DIR/guard.json" -- "$PY" -c 'print(42)'
"$PY" -B -c 'import json,sys; h="a"*64; m={"round":"r1","task":"t1","reviewers":["A","B"],"review_rules":"v1","git":"abcdef0","model_parameters":{"model":"synthetic","temperature":0},"prompt_hash":h,"source_hash":h,"glossary_hash":h,"sample_hash":h,"elapsed_seconds":1,"budget":10,"complete":True}; films={"a":[3,3],"b":[3,3],"c":[3,3]}; base=dict(m,name="base",films=films); candidate=dict(m,name="candidate",films={k:[4,4] for k in films}); json.dump({"baseline":"base","films":{"a":1,"b":1,"c":1},"runs":[base,candidate]},open(sys.argv[1],"w"))' "$DIR/runs.json"
"$PY" -B scripts/benchmark.py rank "$DIR/runs.json"
"$PY" -B scripts/benchmark.py rank benchmarks/history.json
"$PY" -B scripts/test_benchmark.py
```

`sample` 的 ids 是固定母體；兩份 reviews 分別為 `{ "id": 1, "score": 4 }` 陣列，未評項目省略。評分必須先凍結並解決爭議。缺題及格式錯誤回傳非零；缺損視為零分是條件風險，不代表已評。

守衛的 budget_used 和 budget_limit 採同一單位；history 按時間排序，improved 是當輪是否改善。守衛使用 gate 的固定母體及兩份評分推算 98% 和共同低分門檻，並列出阻止原因。允許執行後回報實際命令退出碼與秒數；記錄於標準輸出，由呼叫者保存並更新預算。

新排行的 `films` 對應各片題數；每筆 run 必填名稱、輪次、題組、兩位不同評審、規則、git、模型參數、提示／原文／詞表／樣本的 SHA-256、耗時、預算、完成旗標，以及各片兩位評審原始總分。必須同輪、同題、同評審、同規則及同輸入雜湊。逐片兩評都嚴格高於基準才算勝出；未完成不能勝出。歷史檔僅供凍結路徑唯讀查詢，未記錄欄位未知，不能與新紀錄混排。

## 何時停止

`preflight` 保留所有選中編號。純問號是來源損壞的提示，「若全為零分」的情境不會自行變成評審分數。以 434 句、3 句只有問號為例，若這 3 句都得零分，最高可得 1,724／1,736，仍可達 98 分。若兩位都把這三句判為低分，共同低分上限 2 句就已超過。缺編號、格式異常或時間不合法先修資料，不能刪題重算。

在每一輪或每批要啟動的命令前使用 `guard`。評分尚未開始時，用凍結後的編號和兩個空陣列。不要把仍有爭議的分數標為已解決。狀態檔由試驗負責人保存，下一批開始前更新累計用量、評分與下列資料。

| 條件 | 觸發時機 |
|---|---|
| 預算耗盡 | 已用量大於或等於上限。單位可用秒或 token，同一輪須一致。 |
| 連續無改善 | 歷史尾端連續三筆方向相同且 improved 為 false。依事先凍結的指標填寫，不可改換基準。 |
| 新增明顯退步 | new_obvious_regressions 大於零。用同輪逐句盲評，定義見 [README](../README.md#與其他輪次的關係)。 |
| 分數已不可能通過 | 任一位已確認的失分使最高分低於 98，或已確認共同低分超過 0.5%。 |

阻擋時退出碼為 2，命令不會啟動。放行時保留子命令的正常退出碼，輸出啟動判定、子命令輸出及耗時。這是批次間的檢查，不會中途殺掉已執行的批次。直接啟動模型不會經過這道檢查。舊版同題排行榜的 strict_win 僅表示全片雙評勝出，不表示通過第十一版 98 分門檻。
