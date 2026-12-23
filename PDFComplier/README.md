# PDFComplier 2.0.0

Windows 单文件 Rust 编译服务，同时服务 PDF 卡与编译日志卡。使用说明见 [SKILL.md](skills/PDFComplier/SKILL.md)，测速记录见 [BENCHMARK.md](BENCHMARK.md)。

## 编译效率

111 页、13 块书稿单块增量重编、预加载就绪后连续 10 次：XeLaTeX 0.41–0.49 s，xdvipdfmx 0.60–0.63 s，服务端 1.13–1.18 s（首轮 1.80 s），请求至读到结果中位 1.47 s（含 350 ms 轮询）。日常增量编译目标 3 秒内，超过 6 秒按冷启动、改导言区或跨块引用排查。

提速来源：按章切块、未变块复用、并行编译、页码与目录预测、TikZ 图元缓存、Rust 合并，以及打开书稿时用 `/api/preload` 提前加载文档类与宏包。

## 依赖

程序只导入 Windows 系统 DLL。编译另起 `xelatex.exe` 与 `xdvipdfmx.exe`，二者须来自同一发行版；默认取 exe 旁 `tex/texmfs/install/miktex/bin/x64/`，也可用 `FLORIA_TEX_BIN` 指定目录。另需书稿使用的宏包、字体、图片和输入文件；便携运行带上 `tex/` 即可。运行不依赖 Python、pypdf、Rust 工具链、Node、latexmk、Perl 或额外合并程序。

## 原理

1. 以 `main.tex` 为入口，按章及章内 `\newpage` 标题切成子块，写入 `.build/floria/`。
2. 按导言区、正文、引用与计数器指纹判断复用；只重编改动块，其余复用上次 PDF。
3. 并行执行 XeLaTeX 与 xdvipdfmx，单块通常一遍收敛；页码与目录由合并阶段预测、盖印与重建。
4. Rust 合并各块 PDF、书签、链接与 SyncTeX，成功后原子替换成品；修改中的分块标记 `.dirty`，失败保留旧成品。
5. 打开已有缓存书稿时，预加载进程提前加载文档类和标准宏包前缀；切换书稿更替待用进程，空闲约 15 分钟释放。

## 使用

```powershell
$exe = '.\.claude\preview\pdf\backend\PDFComplier.exe'
& $exe --doctor
& $exe --root . --port 8765 --no-open
& $exe compile PHYSIC --root .
```

网关启动时读取 `.claude/preview/preview.json`。服务仅监听 `127.0.0.1`，默认端口 8765；浏览器打开 `http://127.0.0.1:8765/pdf/index.html#/p/PHYSIC`。脚本调用 `POST /api/compile` 用 `{"book":"PHYSIC","wait":true,"timeout_s":600}`；卡片用 `{"book":"PHYSIC","async":true}` 并轮询 `/api/history?limit=1&book=PHYSIC`。同书并发返回 409。

配置：`FLORIA_PRELOAD` 默认 2（0–3，0 禁用）；`FLORIA_MAX_WORKERS` 默认逻辑处理器减一、上限 16；`FLORIA_WORKER_MIB` 默认 768。记录在书稿 `.build/compile-history.jsonl`，`elapsed` 为服务端受理后耗时，不含后台预加载。分块缓存为 `.build/.floria_fast.json` v4。

## 开发

源码、模板、回归测试和测速脚本均在本目录。从工作区根用 PowerShell 7 构建；首次下载依赖去掉 `-Offline`。

```powershell
.\PDFComplier\build.ps1 -Offline -Integration -Install
.\PDFComplier\benchmark.ps1 -Runs 10 -OpenSeconds 7
```

## 许可

MIT License，见 [LICENSE](LICENSE)。
