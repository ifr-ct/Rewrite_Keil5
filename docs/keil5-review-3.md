# 第三轮审查 · 桌面化前的检查

当前仓库尚无 HEAD，已有暂存文件和未暂存修改。本次检查工作区整体，对照[第二轮](keil5-review-2.md)，不把新发现归因于某次提交。[桌面结构设计](desktop-shell.md)单列。

## 实测与复现

本机运行 `cargo test --workspace --locked --offline`，49 项通过。运行 `npm.cmd --prefix frontend run typecheck` 通过。浏览器测试对象为本次 cargo run 内嵌的 app.js，未重新生成前端产物。Doctor 识别 UV4，探针数为 0。未执行真实构建固件、烧录、设备调试及 Git 写操作。

1. Keil Demo 的 Debug 有 3 个文件、9 个索引符号。打开 main.c 第 1 行第 15 列，点击跳转定义，得到「未找到定义: demo_ctrl」。上轮事件异常消失，但仍不能跳转。CLI 加 --json 证实 IncludePath 已含相对工程目录。crates/project/src/uvprojx.rs:218,355 先拼一次，crates/cli/src/ui.rs:252 原样传递，crates/project/src/cpp_index.rs:109–117 再拼一次。应在导入边界统一绝对路径，以相对和绝对两种方式打开同一工程，均应定位 Core/Inc/demo_ctrl.h。
2. CMake Demo 索引 3 个文件、15 个符号。main.c 第 9 行第 16 列点击跳转定义，成功定位 control.c 第 13 行。跨工程保留两个同名 main.c 标签，没有工程后缀。
3. 1280×720 下 Debug 名称和路径均被截断。底部 10 个页签同时出现，编辑区可见约 18 行。Debug 菜单同时列出 Live、停核、复位及单步命令。建议按会话状态分组，保留完整 Target。

## 规范审查

以下为静态发现，未在真机上复现。行号基于当前快照。

|级别|证据|风险与最小回归测试|
|---|---|---|
|P0|crates/live/src/manager.rs:2353–2378，crates/engine/src/state.rs:154–165|复位未统一递增代次和撤销授权。从 LiveTuneAuthorized 直接复位运行可能保留写权限。模拟复位后用旧授权执行，要求拒绝且写入次数为零。|
|P1|manager.rs:2328,2406,2598|读取停核状态失败时按 false 处理。注入读错应显示未知并禁止依赖运行状态的操作。|
|P1|manager.rs:2263–2265|断点恢复失败后仍继续执行。模拟恢复失败，应标红失效断点并停止自动继续。|
|P1|manager.rs:190–194,2119–2126,2184–2188|寄存器写路径仍缺少活动会话检查。在烧录中和失败后分别验证拒绝。|

同名重连已增加代次及撤权，见 manager.rs:335–343,465 和 crates/cli/tests/acceptance_matrix.rs:782。此次通过不覆盖复位沿用旧授权。

## 规格审查

|级别|证据|风险与最小回归测试|
|---|---|---|
|P1|crates/project/src/build.rs:467–505|未知 preset 回退到首个目标目录。禁止静默回退，错误 preset 执行 Clean 时必须在启动工具前失败。|
|P1|crates/project/src/cmake.rs:233，build.rs:536，frontend/src/project/build.ts:111–126|候选 ELF 在构建前按存在性筛选，同步完成分支未接收新产物。验证空目录首次构建和清理后重建都能定位本次产物。|
|P1|frontend/src/project/build.ts:163–187，project.ts:677,748|失败、取消或清理后仍可能引用旧 ELF。先成功再失败，应禁用自动下载并保留历史记录。|
|P1|frontend/src/editor/tabs.ts:358|构建仍遍历其他工程的未保存标签。验证构建 B 时 A 的磁盘内容与未保存标记不变。|
|P1|crates/project/src/build.rs:61,242,599|构建记录 ID 的路径约束、子进程超时和输出上限仍需补齐。|

已见改进包括保存快照重算未保存状态、保存失败中止构建、切换到缺产物目标清空路径、使用批准的工具路径以及自定义 CMake 目录测试。见 tabs.ts:342、build.ts:85–91、project.ts:387–403、crates/daemon/src/pipe.rs:399–419、cmake.rs:314–357。仍需分别验证写入冲突、工具配置变化与清理场景。
