# Pj18 · LaTeX 论文预览卡 v2.1.0

在 Windows 上预览和增量编译 LaTeX 书稿。`PDFComplier.exe` 内嵌 PDF 卡与编译日志卡，既能独立运行，也能由 Floria 宿主启动。打开书稿即可查看已有 PDF，点击编译后优先更新当前页。

## 2.1.0 的变化

- Rust 调用 Windows.Data.Pdf 渲染页面，在内存中缓存最近使用的 PNG。PDF.js 继续处理书签、链接和坐标，原生渲染失败时接管绘制。
- 编译服务使用 SSE 主动通知结果。断线重连时补发最近记录，连接异常时可查询历史恢复状态。
- 生成当前 PDF 后再补充预加载进程。编译失败时保留上一次成功生成的 PDF。

在同一台电脑上，使用 111 页、13 块书稿进行五轮交替测试。每轮都已完成宏包预加载，仅重编一块。点击到目标页正文更新的中位时间缩短了 **26.2%**。

| 指标 | 2.0.0 | 2.1.0 |
| --- | ---: | ---: |
| 服务端编译中位数 | 1.715 秒 | 1.538 秒 |
| 点击到页面更新中位数 | 2.342 秒 | 1.729 秒 |
| 点击到页面更新范围 | 2.290～3.330 秒 | 1.546～2.944 秒 |
| 每轮查询编译历史 | 6～9 次 | 0 次 |

旧版曾记录的 1.47 秒只计到客户端读到结果。上表的页面更新时间计到正文像素变化后的下一动画帧。冷启动、全量重编和系统负载都会影响结果。详见[测试方法与逐轮数据](PDFComplier/BENCHMARK.md)。

## 独立运行

1. 从 [Releases](https://github.com/bruce2431/Pj18-LaTexEditorCard/releases) 选择所需的 Windows x64 版本。下例将下载的程序命名为 `PDFComplier.exe`。
2. 排版需要同一 TeX 发行版的 `xelatex.exe`、`xdvipdfmx.exe`，以及书稿使用的字体和宏包。程序默认查找 EXE 旁的 `tex/texmfs/install/miktex/bin/x64/`，也可用 `FLORIA_TEX_BIN` 指定工具目录。
3. 将书稿放入各自的子目录，例如 `D:\Books\PHYSIC\main.tex`，在 EXE 所在目录打开 PowerShell。只编译可信的本地书稿。

```powershell
$exe = '.\PDFComplier.exe'
& $exe --doctor
& $exe --root 'D:\Books' --port 8765 --no-open
```

按终端显示的端口访问预览页，例如 [打开 PHYSIC](http://127.0.0.1:8765/pdf/index.html#/p/PHYSIC)。服务只监听本机。需要直接编译时可执行 `& $exe compile PHYSIC --root 'D:\Books'`。

## 在 Floria 中使用

把 PDF 卡放到项目的 `.claude/preview/pdf/`，将 `preview.json` 放到 `.claude/preview/`。启动文件是 `pdf/backend/PDFComplier.exe`。日志卡见 [Pj18-LaTexLogCard](https://github.com/bruce2431/Pj18-LaTexLogCard)。

从 2.0.0 升级时，同时更新 EXE、`pdf/index.html` 和 `pdf/js/`，保留原有 `tex/` 目录。服务优先读取项目里的同名网页文件，只换 EXE 可能继续加载旧界面。

## 开发与验证

运行预览需要浏览器或宿主 WebView。日常使用和 Rust 构建均无需 Python。`paint_benchmark.py` 用于真实点击测速，`viewer_regression.py` 用于浏览器交互回归，只有运行这些开发测试时才需要 Python、Playwright 和 Chrome。

构建脚本按工作区布局查找资源。将 `PDFComplier/` 放在工作区根目录，并准备好 `.claude/preview/pdf/` 与 `.claude/preview/log/` 两张卡的网页资源。使用支持 Rust 2024 的工具链和 PowerShell 7。

```powershell
.\PDFComplier\build.ps1 -Integration
```

依赖已缓存时可加 `-Offline`。加 `-Install` 会备份并替换本机 EXE。开发细节、HTTP 接口和回归条件见 [PDFComplier 使用说明](PDFComplier/README.md)。

## 许可

MIT License，见 [LICENSE](PDFComplier/LICENSE)。PDF.js 保留其随附许可。
