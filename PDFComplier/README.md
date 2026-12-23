# PDFComplier 2.1.0

Windows 单文件 Rust 服务，同时提供 PDF 卡和编译日志卡。[快速开始与升级](../README.md) · [实测数据](BENCHMARK.md)。工作区内的操作手册位于 `.claude/skills/PDFComplier/SKILL.md`。

## 编译效率

111 页书稿单块重编、宏包预加载就绪后，两版各测 5 次。点击到第 93 页正文更新的中位数从 2.342 秒降至 1.729 秒。新版服务端中位数为 1.538 秒。旧版 1.47 秒的历史记录只计到读到结果。

日常增量编译目标为 3 秒内。超过 6 秒时先检查预加载是否就绪、重编块数、XeLaTeX 和 xdvipdfmx 计时及系统负载。

提速来源：按章切块、未变块复用、并行编译、页码与目录预测、TikZ 图元缓存、Rust 合并，以及打开书稿时用 `/api/preload` 提前加载文档类与宏包。

## 依赖

显示需要浏览器或宿主 WebView。两张卡的 HTML、CSS、JavaScript 和 PDF.js 均嵌入 EXE，同名工作区资源存在时优先读取磁盘。Rust 通过系统自带的 Windows.Data.Pdf 渲染页面，PDF.js 负责书签、链接、坐标和渲染失败时的回退。

程序只导入 Windows 系统 DLL。编译另起 `xelatex.exe` 与 `xdvipdfmx.exe`，二者须来自同一发行版；默认取 exe 旁 `tex/texmfs/install/miktex/bin/x64/`，也可用 `FLORIA_TEX_BIN` 指定目录。另需书稿使用的宏包、字体、图片和输入文件；便携运行带上 `tex/` 即可。运行不依赖 Python、pypdf、Rust 工具链、Node、latexmk、Perl 或额外合并程序。

## 原理

1. 以 `main.tex` 为入口，按章及章内 `\newpage` 标题切成子块，写入 `.build/floria/`。
2. 按导言区、正文、引用与计数器指纹判断复用；只重编改动块，其余复用上次 PDF。
3. 并行执行 XeLaTeX 与 xdvipdfmx，单块通常一遍收敛；页码与目录由合并阶段预测、盖印与重建。
4. Rust 合并各块 PDF、书签、链接与 SyncTeX，成功后原子替换成品；修改中的分块标记 `.dirty`，失败保留旧成品。
5. 打开已有缓存书稿时，预加载进程提前加载文档类和标准宏包前缀。生成当前成品后再补充待用进程，切书时更换，空闲约 15 分钟释放。
6. 编译完成后优先请求当前页，同时读取 PDF 结构。Rust 从内存流打开文档，按路径、文件时间戳、页码和渲染尺寸复用 PNG。最近一份文档最多缓存 40 张、合计 64 MiB。文件变动时丢弃旧缓存，避免锁住成品。

## 使用

```powershell
$exe = '.\.claude\preview\pdf\backend\PDFComplier.exe'
& $exe --doctor
& $exe --root . --port 8765 --no-open
& $exe compile PHYSIC --root .
```

网关启动时读取 `.claude/preview/preview.json`。服务仅监听 `127.0.0.1`，默认端口 8765。浏览器打开 `http://127.0.0.1:8765/pdf/index.html#/p/PHYSIC`。

- 脚本调用 `POST /api/compile` 用 `{"book":"PHYSIC","wait":true,"timeout_s":600}`。卡片用 `{"book":"PHYSIC","async":true}`，同书并发返回 409 和在编任务的受理时间。
- `GET /api/events?book=PHYSIC` 按书稿推送完成记录和 PDF 修改时间。重连补发最近一条，心跳间隔 3 秒。仅在连接异常、不支持 SSE 或超过 6.5 秒未收到消息时用 `/api/history` 恢复结果。
- `GET /api/render?book=PHYSIC&v=<mtime>&page=93&w=564&h=798` 返回 PNG，`X-Render-Cache` 标明 `hit` 或 `miss`。`v` 取自 `/api/books` 的 `pdf.mtime`，页码从 1 起。系统可超采样，客户端按画布尺寸显示。版本失效或渲染不可用时返回 409。

配置：`FLORIA_PRELOAD` 默认 2（0–3，0 禁用）；`FLORIA_MAX_WORKERS` 默认逻辑处理器减一、上限 16；`FLORIA_WORKER_MIB` 默认 768。记录在书稿 `.build/compile-history.jsonl`，`elapsed` 为服务端受理后耗时，不含后台预加载。分块缓存为 `.build/.floria_fast.json` v4。

## 开发

从工作区根目录用 PowerShell 7 构建。`build.rs` 从相邻的 `.claude/preview/pdf/` 与 `.claude/preview/log/` 嵌入两张卡，构建前需要备齐两处网页资源。首次下载依赖时去掉 `-Offline`。只做验证时省略 `-Install`，现有 EXE 会保持不变。

```powershell
.\PDFComplier\build.ps1 -Offline -Integration -Install
.\PDFComplier\benchmark.ps1 -Runs 10 -OpenSeconds 7
python -B PDFComplier/paint_benchmark.py --check
python -B PDFComplier/paint_benchmark.py --native --cpu --out ./paint.jsonl
```

### 测试工具

| 文件 | 用途 | 使用条件 |
| --- | --- | --- |
| `benchmark.ps1` | 测提交到查到编译结果的时间，沿用旧版轮询口径 | PowerShell 7 |
| `paint_benchmark.py` | 测点击到目标页文字变化后的下一动画帧。`--cpu` 记录整机与 Defender 占用 | Python、Playwright、Chrome |
| `viewer_regression.py` | 由上一个脚本的 `--check` 调用，验证渲染、缓存、宿主消息、定位、切书和断流回退 | 与浏览器测速共用环境 |

以上脚本使用本地 `PHYSIC` 的副本，依赖既有 `main.pdf`、`main.synctex.gz`、`image/`、`.build/` 和第四章指定段落。第 93 页、111 页总数和 62 条书签是该样本的回归条件。普通书稿无需满足这些条件。Rust 构建和 EXE 运行都不调用这两个 Python 文件。

用 `--compare <旧版EXE>` 交替测试两个版本，每批选用新文件名。不要与 Rust 构建并行测速。`.build/compile-history.jsonl` 中的 `elapsed` 只覆盖后端阶段。

## 许可

MIT License，见 [LICENSE](LICENSE)。
