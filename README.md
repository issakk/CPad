# CPad

一个 Windows 上的文本编辑器实验项目：用 [CPUI](https://github.com/DEEIX-AI/cpui) 0.4 做外壳界面，
把 [Scintilla](https://www.scintilla.org/) 作为原生子窗口嵌入编辑区，复用它现成的高亮、折叠、
列选择（Alt + 拖动）和多光标（Ctrl + 点击添加光标）能力。

目前只支持 Windows，且只实现最基本功能：

- 文本编辑（多光标、列选择、代码折叠、语法高亮、行号）
- 新建 / 打开 / 保存 / 另存为（`Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S`）
- 左侧文件框：选择文件夹、展开目录、点击文件打开，可拖动调整宽度
- 关闭或切换文件时提示未保存修改

## 构建

本地不要求编译，仓库通过 GitHub Actions 在 `windows-latest` 上构建：

- 工作流：`.github/workflows/windows.yml`
- 产物：`cpad-windows-x64`（`cpad.exe`）

也可以在有 MSVC 工具链的 Windows 机器上执行 `cargo build --release`。
