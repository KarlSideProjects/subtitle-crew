# Windows x64 封裝與驗收

在 Windows 開發機裝好穩定版 Rust MSVC、Visual Studio C++ 建置工具與包含 `fxc.exe` 的 Windows SDK。使用 64 位元 Windows PowerShell 在專案根目錄執行以下指令。一般使用者只需解壓縮發行包並雙擊 `Install.cmd`。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Verify.ps1
```

建置採用 Cargo.lock，核對 x64 GUI 標頭、安裝腳本語法及 CDN 清單，只打包內嵌圖示的執行檔、桌面捷徑圖示、字卡腳本、授權、安裝入口和清單。產物在 `target/SubtitleCrew-Windows-x64.zip` 和同名 `.zip.sha256`。不將產物、快取或第三方執行檔加入 Git。若已有交叉建置的 release 執行檔，可用 `pwsh -File scripts/windows/Build.ps1 -CrossBuilt` 封裝。GPUI 必須使用同版本 HLSL 經 Windows SDK 編出的 16 個著色器，不能用 debug 的空白檔。

驗收前關閉字幕小隊，在可連網、有桌面的測試帳號執行。腳本以含中文和空白的臨時目錄隔離安裝及捷徑，驗證雜湊、模擬舊版移除、鎖住圖示檔導致更新失敗時還原程式、保留專案、捷徑目標與圖示、分別移除測試用 torchaudio 模組、FFprobe 後修復、再裝、合成影片取樣、英文 OCR 及主視窗回應。完成後清除測試目錄。另在實機雙擊 Install.cmd，確認桌面捷徑、中文路徑選檔、取消、儲存和重開。斷線時應停止並顯示原因，恢復連線後重跑。Linux 的 `./scripts/check.sh` 另驗證合成翻譯及 UI 流程。

GitHub Actions 在 Windows Server 2022 驗收。公開前從同一提交的草稿下載 ZIP 和校驗檔測試，執行 `Verify.ps1 -SkipWindow -FullAmd`。安裝腳本變更推送時，使用 v0.1.0 已發行且核對過雜湊的主程式，搭配本次安裝腳本與字卡腳本執行 `Verify.ps1 -SkipWindow`。這項測試不驗證桌面開窗，也不重新建置 Rust。

安裝失敗時先看畫面上的步驟與退出碼。若是建立執行環境失敗，請查閱 `%LOCALAPPDATA%\SubtitleCrew\install-error.log` 最後幾行。重跑會更新紀錄，分享前請遮掉私人路徑和連線資訊。

## 依賴來源

安裝工具使用的 Visual C++ 14.44 執行庫來自 `https://repo.anaconda.com/pkgs/main/`，micromamba 和程式依賴來自 `https://conda.anaconda.org/conda-forge/`。安裝器從 NuGet 取得暫用的 7-Zip，先核對這三份壓縮檔的 SHA-256，再由 micromamba 依 `runtime.lock` 的固定網址及 SHA-256 建立環境。安裝期間用 `subst` 暫時指向本機安裝目錄，避免解壓縮程式讀錯中文路徑，結束時解除。快取保留在本機。清單更新會建立新目錄。工具驗證通過後，先暫存移走舊版主程式、字卡腳本、授權、圖示與程式旁的 VC 執行庫，再複製新版並建立捷徑。複製或建立捷徑失敗時會嘗試還原程式檔。更新時會等新版主視窗連續三次回應才移除備份。若提前退出，會還原原有程式和捷徑。只移除符合舊版範本的桌面啟動批次檔。

更新清單時用 micromamba 對 conda-forge 的 win-64 平台解析 `python=3.13 tesseract=5.5.1 libcurl ffmpeg`，輸出含 SHA-256 的 explicit 清單。保留 libcurl，這版 Tesseract 啟動會用到它。換版後須重跑驗收，確認中文路徑可實際產生 TSV，不能只看版本或字庫列表。


## 本機語音辨識

安裝器使用內附 Python 和 pip，從 PyPI、PyTorch 的 CDN 取得 `asr-wheels.lock` 列出的 Windows x64 CPU 套件。CPU 清單與 `runtime.lock` 共同決定安裝目錄，舊版可原地升級。更新相依套件時核對 PyTorch、torchaudio 版本相同，再確認可載入 Cohere 模型類別及字詞對齊工具。

安裝時以 NVIDIA 驅動提供的 `nvidia-smi.exe` 讀取驅動版本和 GPU 運算能力，再由 `Select-CudaVariant` 選擇 `asr-cu126.lock`（約 2.59 GB）或 `asr-cu128.lock`（約 2.87 GB）。只下載其中一組 PyTorch 與 torchaudio，所有套件都固定網址及 SHA-256。安裝後實測 CUDA 矩陣運算，失敗時檢查並還原 CPU 版。沒有相容顯卡的全新安裝只下載 CPU 版。驅動更新或下載中斷可再執行 Install.cmd。

在 NVIDIA 實機驗收時，確認安裝器通過運算檢查，選取合成影片第二軌後畫面顯示 NVIDIA GPU。關閉程式，設 `$env:CUDA_VISIBLE_DEVICES='-1'` 後從同一個 PowerShell 啟動主程式，應改顯示 CPU，字幕仍對應第二軌。

Windows 11 偵測到相容的 Radeon 或 Ryzen AI 和驅動時，會從 NuGet、PyPI 與 AMD 下載約 2.25 GB 的 Python 3.12 和 ROCm 7.2.1 元件，雜湊見 InstallAmd.ps1、asr-amd.lock 與 asr-wheels.lock。安裝器在獨立的 amd 目錄驗證 Cohere 模組、時間對齊和 GPU 矩陣運算，成功才建立 ready 標記。更新驅動後可重跑 Install.cmd。

安裝、更新及實際辨識時，AMD 子程序指定套件內建的 `custom` 目標，避免搬移後再呼叫指向暫存磁碟的 `offload-arch.exe`。若看到舊版的啟動器錯誤，請更新至 v0.1.20 或以上。無須手動建立 Z 槽或另外安裝 Python。

推送時 Windows CI 用 Verify.ps1 -SkipWindow -FullAmd 模擬相容顯卡，下載整套 AMD 元件，驗證匯入、時間對齊和無 GPU 時保留原環境。不加 -FullAmd 時改測套件安裝中斷的情境。實機請用合成影片選第二軌，確認顯示 AMD GPU，再關閉程式，設定 `$env:HIP_VISIBLE_DEVICES='-1'` 重開，確認仍能透過其他裝置完成同一軌辨識。

可在模型管理預先下載，或選軌時按需下載 [Cohere Transcribe 2.0](https://huggingface.co/CohereLabs/cohere-transcribe-2.0)。權重、分詞器與設定的版本、大小及 SHA-256 見 `scripts/cohere-model.json`。快取在 `%LOCALAPPDATA%\SubtitleCrew\asr\cohere-transcribe-2.0`，跨版本重用。下載中斷會保留 `.part`，下次要求續傳。驗證成功後才改為正式檔名。每次辨識的 WAV 和 SRT 使用獨立暫存目錄，工作結束時清理。Windows 自動驗收不下載模型。
