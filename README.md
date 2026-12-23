# Pj18 · LaTeX 论文预览卡 v2.0.0

纯黑白极简的 LaTeX 书稿预览与增量编译工具。单文件 Rust 服务 `PDFComplier.exe` 同时支撑 PDF 卡和编译日志卡，打开书稿即见 PDF，改一章只重编该章。

## 亮点

- **单章增量 1~2 秒**：预加载文档类与宏包后，111 页、13 块书稿单块连续 10 次重编服务端 1.13–1.18 秒，从提交到读到结果中位 1.47 秒。
- **单文件运行**：不再需要 Python、pypdf、Perl、latexmk、Node 或额外合并程序。
- **按章并行**：按章及章内 `\newpage` 标题切块，未变块复用，改动块并行编译。
- **并行与调度**：默认逻辑核数减一、上限 16 个工作预算，按内存限制并行。
- **忠实还原**：页码与目录预测盖印，书签、链接与 SyncTeX 由 Rust 合并，失败保留旧成品。
- **前端内嵌**：exe 内嵌 PDF 卡和日志卡资源，单独携带 exe 也能打开预览界面。
- **可脚本化**：完整 HTTP API，支持同步等待与异步轮询。

## 依赖

- Windows x64。
- 同一发行版的 `xelatex.exe` 与 `xdvipdfmx.exe`，以及书稿用到的宏包与字体。
- 默认读取 exe 旁 `tex/texmfs/install/miktex/bin/x64/`，可用 `FLORIA_TEX_BIN` 指定其他 TeX 目录。
- 用 `PDFComplier.exe --doctor` 核对实际路径。

## 使用

从 [Releases](https://github.com/bruce2431/Pj18-LaTexEditorCard/releases) 下载 `PDFComplier-v2.0.0-win64.exe`，放好 TeX 环境后运行：

```powershell
$exe = '.\PDFComplier.exe'
& $exe --doctor
& $exe --root "F:\path\to\books" --port 8765 --no-open
& $exe compile PHYSIC --root "F:\path\to\books"
```

浏览器打开 `http://127.0.0.1:8765/pdf/index.html#/p/PHYSIC`。作为 Floria 预览卡时，把 `pdf/` 与 `preview.json` 放入项目 `.claude/preview/`，由网关按 `preview.json` 拉起 exe。编译日志卡见 [Pj18-LaTexLogCard](https://github.com/bruce2431/Pj18-LaTexLogCard)。

书稿以 `main.tex` 为入口，`image/` 放配图；`.build/` 存放可再生产物，可整删。

## HTTP 接口

- `POST /api/compile`：脚本用 `{"book":"PHYSIC","wait":true,"timeout_s":600}`；卡片用 `{"book":"PHYSIC","async":true}` 后轮询 `GET /api/history?limit=1&book=PHYSIC`。
- 常用：`GET /api/books`、`/api/read`、`/api/pdf`、`/api/sync`、`/api/log`、`/api/health`；`POST /api/write`、`/api/newbook`、`/api/preload`。
- 同书并发返回 HTTP 409。

完整说明见 [`skills/PDFComplier/SKILL.md`](skills/PDFComplier/SKILL.md)，编译原理与效率细节见 [`PDFComplier/README.md`](PDFComplier/README.md) 与 [`PDFComplier/BENCHMARK.md`](PDFComplier/BENCHMARK.md)。

## 目录

```
pdf/                 PDF 卡前端、启动脚本与 PDFComplier.exe
preview.json         网关后端清单
PDFComplier/         Rust 源码、模板、构建脚本、测速与缓存逻辑
skills/PDFComplier/  PDFComplier 使用技能
```

构建与测试（Rust 2024 工具链）：

```powershell
.\PDFComplier\build.ps1 -Offline -Integration -Install
.\PDFComplier\benchmark.ps1 -Runs 10 -OpenSeconds 7
```

## 许可

MIT License，见 [LICENSE](LICENSE)。
