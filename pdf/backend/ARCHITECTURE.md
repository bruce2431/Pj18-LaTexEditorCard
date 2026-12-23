# PDF 卡编译服务 2.1.0

开发入口在工作区根目录的 [PDFComplier](../../../../PDFComplier/README.md)。服务源文件、模板、构建脚本、回归测试和本机测速脚本都在那里。

当前目录放置 `PDFComplier.exe`、`启动.bat` 和便携式 MiKTeX 的 `tex/`。网关从 `../../preview.json` 读取服务启动参数。直接运行 exe 会在本机浏览器打开预览界面，运行 `PDFComplier.exe --doctor` 可以查看实际选中的排版程序。

浏览器端资源仍在 PDF 卡和日志卡各自目录内。构建时也会把它们嵌入 exe，单独携带程序时可用。编译需要 XeLaTeX、xdvipdfmx、所用宏包及字体。

PDF 卡按书稿订阅 `/api/events`，由 Rust 在编译完成后推送结果。`/api/render` 通过 Windows.Data.Pdf 渲染并缓存 PNG。界面、书签、链接和标记仍由浏览器处理，原生渲染异常时用内嵌的 PDF.js 回退。

服务应用不依赖 Python、pypdf、floria_merge.exe 或规划 DLL。旧版本归档在工作区的 `.achrives/backups/pdf-card/legacy-20261223-1916/`，不参与运行。
