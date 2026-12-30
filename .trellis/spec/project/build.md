# 构建与校验

不要在本项目本地编译或运行构建校验。

- 不要执行 `cargo build`、`cargo check`、`cargo test`、`cargo clippy` 等本地编译命令（包括指定 Windows target 的交叉检查）。
- 改动完成后推送（`git push`），由 GitHub Actions 工作流 `.github/workflows/windows.yml` 在 `windows-latest` 上构建验证（`cargo build --release`，产物 `cpad-windows-x64`）。
- 本地只做代码阅读、修改和查看 CI 结果（如 `gh run view` / `gh run list`），不自行编译验证。
