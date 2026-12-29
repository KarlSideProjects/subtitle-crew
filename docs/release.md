## 修正 Windows 更新時的 AMD 語音工具錯誤

- 安裝、更新、測試裝置和語音辨識時，AMD 工具會直接使用隨附的 ROCm 套件，避免因暫存磁碟已移除而出現 `offload-arch.exe` 找不到 Python 的錯誤。
- 更新視窗不再顯示已知的 TorchAudio 時間對齊棄用警告。程式仍會測試時間對齊和 GPU 運算，驗證未通過時保留原本的辨識工具。

若舊版更新未完成，請關閉字幕小隊，解壓縮新版 Windows 安裝包後執行 `Install.cmd`。無須建立 Z 槽或手動刪除原有工具。

## 安裝方式

v0.1.13 以上可從首頁一鍵更新。更早版本請先儲存進度、關閉程式，再手動安裝。

- Ubuntu 24.04 以上 x64 桌面請雙擊 SubtitleCrew-Linux-x64.deb，依系統提示授權。另提供 tar.gz 壓縮版。
- Windows 10／11 x64 請解壓縮 SubtitleCrew-Windows-x64.zip，雙擊 Install.cmd。

本軟體僅限非商用。
