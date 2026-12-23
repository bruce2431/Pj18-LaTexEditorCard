---
name: PDFComplier
description: PDFComplier使用说明
---

# PDFComplier

## 定位

`PDFComplier.exe` 是单文件 Rust 后端，同时服务 PDF 卡与日志卡。源码在项目根 `PDFComplier/`，运行文件在 `.claude/preview/pdf/backend/`。只处理可信的本地 TeX 源。

## 依赖

- Windows x64，无需 Python、Perl、Node、latexmk、Rust 工具链。
- 需要同一发行版的 `xelatex.exe` 与 `xdvipdfmx.exe`，以及书稿用到的宏包与字体。
- 默认取 exe 旁 `tex/texmfs/install/miktex/bin/x64/`；用 `FLORIA_TEX_BIN` 指向其他 TeX bin 目录。
- 用 `PDFComplier.exe --doctor` 核对实际选中路径。

## 命令行

```powershell
$exe = '.\.claude\preview\pdf\backend\PDFComplier.exe'
& $exe --doctor
& $exe --root . --port 8765 --no-open
& $exe compile PHYSIC --root .
& $exe --version
```

独立运行可双击 exe 或 `pdf/backend/启动.bat`。浏览器打开 `http://127.0.0.1:8765/pdf/index.html#/p/PHYSIC`。

## HTTP API

- 脚本同步等待：`POST /api/compile`，请求体 `{"book":"PHYSIC","wait":true,"timeout_s":600}`，终态立即返回；超时后后台继续。
- 卡片用 `{"book":"PHYSIC","async":true}` 异步提交。`GET /api/events?book=PHYSIC` 主动推送结果，重连补发最近一条。断流或代理缓冲时用 `GET /api/history?limit=1&book=PHYSIC` 恢复。
- Rust 通过 Windows.Data.Pdf 渲染并缓存 PNG。`GET /api/render` 带 `book`、`v`（PDF 修改时间，毫秒）、`page`、`w`、`h`。响应头 `X-Render-Cache` 标明命中与否。原生渲染失败时由浏览器回退到 PDF.js。
- 同书并发返回 HTTP 409；中文参数走 UTF-8 JSON 或 URL 编码。
- 常用接口：`GET /api/books`、`/api/read`、`/api/pdf`、`/api/sync`、`/api/log`、`/api/health`；`POST /api/write`、`/api/newbook`、`/api/preload`。
- 前端读 `/pdf/index.html`；编译完成后先更新 PDF 时间戳再加载，避免重复重绘。

## 提速与配置

- 打开书稿后由前端调用 `POST /api/preload` 预热文档类与宏包。`timings[].preloaded`、`preload_ready` 可确认是否生效。当前成品生成后再补充预加载进程。
- 日常增量编译目标 3 秒内，超过 6 秒先查冷启动、导言区改动、跨块引用或机器负载。
- `FLORIA_PRELOAD` 默认 2（0–3，0 禁用）；`FLORIA_MAX_WORKERS` 默认逻辑核数减一、上限 16；`FLORIA_WORKER_MIB` 默认 768。
- 修改大纲、宏包、图或交叉引用会级联重建；缓存日志在 `<书稿>/.build/compile-history.jsonl`。

## 排错

- 读 `<书稿>/.build/compile-history.jsonl`，看 `ok`、`reason_code`、`phases`、`chunks`、`timings`。
- 编译失败切日志卡或查 `<书稿>/.build/main.log`；`\appendix` 返回 `has_appendix`。
- 点击到显示用 `python -B PDFComplier/paint_benchmark.py --native --cpu --out ./paint.jsonl`，浏览器回归用 `--check`。开发测试需要 Python、Playwright 和 Chrome。`PDFComplier/benchmark.ps1` 只测到查询到结果，详见 `PDFComplier/BENCHMARK.md`。
- 构建与回归：从工作区根运行 `.\PDFComplier\build.ps1 -Offline -Integration -Install`。
