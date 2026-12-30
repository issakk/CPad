# CPad

一个 Windows 上的文本编辑器实验项目：用 [CPUI](https://github.com/DEEIX-AI/cpui) 0.4 做外壳界面，
把 [Scintilla](https://www.scintilla.org/) 作为原生子窗口嵌入编辑区，复用它现成的高亮、折叠、
列选择（Alt + 拖动）和多光标（Ctrl + 点击添加光标）能力。界面按 Notepad++ 的布局和菜单组织。

目前只支持 Windows，已实现：

- 菜单栏：文件、编辑、搜索、视图、编码、语言、设置、工具、宏、运行、窗口、?（菜单为真实下拉菜单）
- 工具栏、标签页、状态栏和可拖动的左侧文件夹树（按文件类型显示图标，双击/回车打开文件）
- 多标签页文档，保留每个标签页的撤销历史和光标位置
- 新建 / 打开 / 重新载入 / 保存 / 另存为 / 保存全部 / 关闭 / 关闭全部
- 编辑：撤销、重做、剪切、复制、粘贴、删除、全选、行操作、大小写转换、缩进
- 搜索：查找栏（区分大小写、全词、正则）、替换、全部替换、转到行
- 视图：自动换行、显示空白字符/行尾符/行号、缩放、全屏、置顶、文件夹面板与工具栏开关
- 编码：UTF-8、UTF-8-BOM、UTF-16 LE、UTF-16 BE（按文件 BOM 识别并在保存时写回；无法无损解码的 ANSI/GBK 或二进制文件会拒绝打开，避免保存时破坏原文件）
- 文件保护：保存采用临时文件 + 原子替换；拒绝打开超过 100 MB 的文件
- 语言：常用语言/标记与数据/脚本/配置分组，根据扩展名自动识别，也可手动切换
- 外观：跟随系统 / 浅色 / 深色

## 常用快捷键

| 操作 | 快捷键 |
| --- | --- |
| 新建 / 打开 / 保存 / 另存为 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Alt+S` |
| 保存全部 / 关闭 / 关闭全部 | `Ctrl+Shift+S` / `Ctrl+W` / `Ctrl+Shift+W` |
| 重新载入 | `Ctrl+R` |
| 撤销 / 重做 / 全选 | `Ctrl+Z` / `Ctrl+Y` / `Ctrl+A` |
| 复制当前行 / 删除当前行 / 转置行 | `Ctrl+D` / `Ctrl+L` / `Ctrl+T` |
| 上移 / 下移当前行 | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` |
| 转为大写 / 转为小写 | `Ctrl+Shift+U` / `Ctrl+U` |
| 查找 / 替换 / 转到行 | `Ctrl+F` / `Ctrl+H` / `Ctrl+G` |
| 查找下一个 / 上一个 | `F3` / `Shift+F3` |
| 放大 / 缩小 / 还原 | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| 下一个 / 上一个标签页 | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| 全屏 | `F11` |

## 构建

本项目不在本地编译，构建与校验统一通过 GitHub Actions 在 `windows-latest` 上完成：

- 工作流：`.github/workflows/windows.yml`
- 产物：`cpad-windows-x64`（`cpad.exe`，GUI 子系统，不显示控制台窗口）
- 手动触发（`gh workflow run windows.yml`）时额外运行 `.github/scripts/capture-ui.ps1`，把界面截图上传为 `ui-snapshot` 产物供检查
