## Windows 與 Linux 雙平台發行

- Windows 10／11 x64 請完整解壓縮 `SubtitleCrew-Windows-x64.zip`，雙擊 `Install.cmd`。
- Ubuntu 24.04／相容 Linux x64 桌面需要 glibc 2.39 以上和 Vulkan。解壓縮 `SubtitleCrew-Linux-x64.tar.gz`，在資料夾中執行 `./Install.sh`，之後從應用程式選單開啟「字幕小隊」。

兩版的依賴均透過外部來源安裝，首次使用語音辨識才會下載約 4.3 GB 模型。更新前請先關閉字幕小隊。新版保留原有專案，請另行備份重要字幕。

本版加入雙平台成品驗收、分項測試、介面失敗診斷及提交後索引更新。附檔 `GPU-matrix.md` 記錄本輪合成語音實測結果，未驗證的硬體不列為通過。

本軟體僅限非商用，詳見安裝包中的 LICENSE。
