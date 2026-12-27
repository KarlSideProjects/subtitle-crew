# Windows x64 封裝與驗收

在 Windows 開發機裝好穩定版 Rust MSVC、Visual Studio C++ 建置工具與包含 `fxc.exe` 的 Windows SDK。使用 64 位元 Windows PowerShell 在專案根目錄執行以下指令。一般使用者只需解壓縮發行包並雙擊 `Install.cmd`。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Verify.ps1
```

建置採用 Cargo.lock，核對 x64 GUI 標頭、安裝腳本語法及 CDN 清單，只打包內嵌圖示的執行檔、桌面捷徑圖示、字卡腳本、授權、安裝入口和清單。產物在 `target/SubtitleCrew-Windows-x64.zip` 和同名 `.zip.sha256`。不將產物、快取或第三方執行檔加入 Git。若已有交叉建置的 release 執行檔，可用 `pwsh -File scripts/windows/Build.ps1 -CrossBuilt` 封裝。GPUI 必須使用同版本 HLSL 經 Windows SDK 編出的 16 個著色器，不能用 debug 的空白檔。

驗收前關閉字幕小隊，在可連網、有桌面的測試帳號執行。腳本以含中文和空白的臨時目錄隔離安裝及捷徑，驗證雜湊、模擬舊版移除、鎖住圖示檔導致更新失敗時還原程式、保留專案、捷徑目標與圖示、分別移除測試用 whisper-cli、FFprobe 後修復、再裝、合成影片取樣、英文 OCR 及主視窗回應。完成後清除測試目錄。另在實機雙擊 Install.cmd，確認桌面捷徑、中文路徑選檔、取消、儲存和重開。斷線時應停止並顯示原因，恢復連線後重跑。Linux 的 `./scripts/check.sh` 另驗證合成翻譯及 UI 流程。

GitHub Actions 在 Windows Server 2022 驗收。發佈時直接下載該版 ZIP 和校驗檔測試。安裝腳本變更推送時，使用 v0.1.0 已發行且核對過雜湊的主程式，搭配本次安裝腳本與字卡腳本執行 `Verify.ps1 -SkipWindow`。這項測試不驗證桌面開窗，也不重新建置 Rust。

安裝失敗時先看畫面上的步驟與退出碼。若是建立執行環境失敗，請查閱 `%LOCALAPPDATA%\SubtitleCrew\install-error.log` 最後幾行。重跑會更新紀錄，分享前請遮掉私人路徑和連線資訊。

## 依賴來源

安裝工具使用的 Visual C++ 14.44 執行庫來自 `https://repo.anaconda.com/pkgs/main/`，micromamba 和程式依賴來自 `https://conda.anaconda.org/conda-forge/`。安裝器從 NuGet 取得暫用的 7-Zip，先核對這三份壓縮檔的 SHA-256，再由 micromamba 依 `runtime.lock` 的固定網址及 SHA-256 建立環境。安裝期間用 `subst` 暫時指向本機安裝目錄，避免解壓縮程式讀錯中文路徑，結束時解除。快取保留在本機。清單更新會建立新目錄。工具驗證通過後，先暫存移走舊版主程式、字卡腳本、授權、圖示與程式旁的 VC 執行庫，再複製新版並建立捷徑。複製或建立捷徑失敗時會嘗試還原程式檔。只移除符合舊版範本的桌面啟動批次檔。

更新清單時用 micromamba 對 conda-forge 的 win-64 平台解析 `python=3.13 tesseract=5.5.1 libcurl ffmpeg whisper.cpp llvm-openmp`，輸出含 SHA-256 的 explicit 清單。保留 libcurl，這版 Tesseract 啟動會用到它。換版後須重跑驗收，確認中文路徑可實際產生 TSV，不能只看版本或字庫列表。


## 本機語音辨識

安裝時下載 CPU 版 whisper.cpp 和 llvm-openmp，驗收執行 `whisper-cli --version`。第一次選擇音軌才會從 Hugging Face 下載多語版 `ggml-base.bin`，固定版本、大小與 SHA-256 見 `src/asr.rs`。模型存放於 `%LOCALAPPDATA%\SubtitleCrew\asr`，可跨版本重用。音訊和辨識結果使用個別暫存目錄，結束時清理。更新工具時請驗證 CPU 版可在中文路徑下用相對檔名輸入 WAV、輸出 SRT。自動驗收使用合成音訊和模擬辨識結果，不會呼叫真實模型。
