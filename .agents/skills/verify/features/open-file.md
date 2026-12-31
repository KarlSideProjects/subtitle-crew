# 開啟檔案

使用者從首頁選字幕或影片，看到句數後就能開始翻譯。取消或選到壞檔時會留在首頁。

## Sub-features

- `open-srt` 開啟外掛字幕。
- `open-video` 取出影片內嵌的文字字幕。
- `open-cancel` 取消選檔。
- `open-bad` 選到無法讀取的檔案。

## How to get to it (user POV)

- 首頁按「選擇影片、音訊或字幕檔」。
- 已開檔後，按上方「換檔」。
- 把檔案拖進視窗。

## Driving it with verify.sh

Preconditions: 剛啟動，停在首頁。

- **取消選檔。** `$v answer cancel`、`$v click 200 538`、`$v wait SMOKE_FILE_CANCELLED`。首頁不變。再執行 `$v answer`。
- **選到壞檔。** `echo 'not a subtitle' > $R/bad.srt`、`$v pick $R/bad.srt`、`$v click 200 538`、`$v wait SMOKE_FILE_FAILED`、`$v shot bad`。首頁下方說明第 1 段開頭不是字幕編號。Big5 檔會提示另存成 UTF-8，用 `printf '1\n00:00:01,000 --> 00:00:02,000\n\xa7\x41\n' > $R/big5.srt` 產生。
- **開啟字幕。** `$v pick $R/sample.srt`、`$v click 200 538`、`$v wait 'SMOKE_JOURNEY ready'`、`$v shot ready`。左側顯示「已開啟 sample.srt」和「共 3 句」。
- **開啟影片。** 另開一個實例。先做影片：
  `ffmpeg -loglevel error -f lavfi -i color=size=320x240:rate=1:duration=7 -i $R/sample.srt -map 0 -map 1 -c:v mpeg4 -c:s srt $R/sample.mkv`
  再 `$v pick $R/sample.mkv`、`$v click 200 538`、`$v wait 'SMOKE_JOURNEY ready'`、`$v shot video`。畫面顯示 `sample.mkv`、字幕語言和「改用音軌聽寫」。
- **小視窗。** `$v size 980 660`、`$v shot video-small`。按鈕沒有被切掉或重疊。

## Gotchas

- 拖放需要視窗管理員，這個環境驅動不了，要回報「未驗」。
- 開影片後，左側開始鈕會往下移。座標不能沿用字幕檔的，請先截圖。
- 合成影片是全黑的，畫格預覽全黑屬正常。
- 測試版首頁固定顯示示範更新「v1.2.3」，不代表真的有新版。
