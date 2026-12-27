# 字幕小隊 Linux x64

適用 Ubuntu 24.04 以上相容桌面或 Debian 系桌面，需 glibc 2.39 以上和可用的 Vulkan 驅動。Debian 13 符合 glibc 版本需求。

下載同一版的 `SubtitleCrew-Linux-x64.tar.gz` 和校驗檔。從終端機解壓縮並安裝。

```bash
sha256sum --check SubtitleCrew-Linux-x64.tar.gz.sha256
tar -xzf SubtitleCrew-Linux-x64.tar.gz
cd SubtitleCrew-Linux-x64
./Install.sh
```

安裝完成後，從應用程式選單開啟「字幕小隊」。重跑新版的安裝指令即可更新。程式放在 `${XDG_DATA_HOME:-$HOME/.local/share}/SubtitleCrew`，模型快取和自行儲存的專案會保留。安裝程式會透過系統授權安裝缺少的 APT 套件。

語音辨識的套件由 PyTorch 和 PyPI 下載。安裝器會根據 NVIDIA 驅動或 AMD ROCm 裝置條件選擇套件，實際運算未通過會改裝 CPU 版。GPU 安裝可達數 GB。也可執行 `SUBTITLE_CREW_ASR_DEVICE=cpu ./Install.sh` 直接安裝 CPU 版，或以 `./Install.sh --without-asr` 跳過語音辨識工具。已自備系統依賴時可加上 `--skip-system-tools`。第一次選音軌才會下載約 4.3 GB 的模型。

## 建置及驗收

在 Ubuntu 24.04 執行 `cargo build --locked --release` 後，執行 `./scripts/linux/build.sh`。安裝包和校驗檔會寫入 `target/`。發行執行檔需使用 Rust 的 `--remap-path-prefix` 控制建置路徑留存。

執行 `./scripts/linux/verify.sh` 可在隔離的測試目錄驗證雜湊、安裝、更新、圖示及以合成字幕開窗。測試機需預先安裝 Linux 執行依賴和 Xvfb、xauth、x11-utils、dbus-x11。加上 `--with-asr` 會驗證 CPU 語音套件下載、匯入及時間對齊。相容 GPU 與真實模型須另行測試。
