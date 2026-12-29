# Rust MCU Studio 第二轮复查

本轮以 [首轮报告](keil5-review.md) 为基线。仓库尚无提交，结论适用于当前工作区，无法判断新发现的问题何时引入。

## 实测

- 本机运行 `cargo test --workspace --locked --offline`，20 项通过。离线编译 mcu-cli 成功。测试覆盖 HTTP 服务和模拟探针，未覆盖浏览器按钮事件。
- Keil Demo 的 Debug 目标能打开 main.c，索引 5 个文件、21 个符号。CMake Demo 能打开另一个 main.c，索引 2 个文件、5 个符号。首轮两个示例缺少源码的问题已解决。
- Keil Demo 在 main.c 第 1 行第 16 列点击「跳转定义」，CMake Demo 在第 8 行第 15 列的 control_step 上点击同一按钮，均无跳转。控制台报 `TypeError: Cannot read properties of undefined (reading 'includes')`。app.js:2395 直接绑定处理函数，909–914 行将 MouseEvent 当成光标上下文。建议改为 `() => triggerGotoDefinition()`，保留 Ctrl+Click 显式传入上下文的路径。分别验证头文件和函数定义。F12 本次未观察到跳转，未确认按键是否送达页面。
- CMake Demo 点击「构建」显示 Failed。CLI 加 --trust --json 返回 NOT_FOUND，退出码 1。缺少 cmake 时不再误报成功。随后点击「下载计划」仅显示系统找不到文件，未指出缺失的 ELF 路径。
- Doctor 检出 UV4，探针数为 0。未执行 UV4 编译、实际 CMake 成功构建、真机烧录或硬件写入。

## 规范审查

已有回归证据见 crates/cli/tests/acceptance_matrix.rs:645–778、crates/engine/src/model.rs:625–644 及 crates/cli/tests/ui_server.rs:136–165。调参值与授权绑定、缺失期望值、受限模式缺失、寄存器写入重放、未校验烧录后旧身份失效、跨来源请求及缺少令牌均已增加保护。以下为静态发现，需补测。

| 优先级 | 位置 | 风险和验收条件 |
|---|---|---|
| P0 | crates/live/src/manager.rs:289,331,390–398,947 及 crates/engine/src/state.rs:33,53 | 关闭会话未撤销授权，每次连接从零计算代次。同名会话连接同探针同固件时，旧授权可能仍匹配。拒绝重复 ID，断连后撤销旧授权。模拟重连后验证旧授权被拒且写入次数为零。 |
| P1 | crates/live/src/manager.rs:1181,1229,1341,1425,1486–1490 | 寄存器提案及写入缺少活动状态检查。烧录中或失败后，会话仍可被选中。两种状态均应拒绝提案和执行。 |
| P1 | crates/cli/ui/app.js:983–1019 | 保存请求发出后继续输入，响应回来时用当前文本更新保存基线，可能把未落盘内容标为已保存。应以发出时的文本为基线，验证保存期间的新编辑仍标为未保存。 |
| P1 | crates/cli/ui/app.js:1033–1046,1402–1416 | 构建前遍历所有工程的未保存标签，只收集成功项。用户取消覆盖或保存失败后仍继续构建。应限定当前工程，冲突时停止并定位文件。 |
| P1 | crates/cli/ui/app.js:311,1487,2356,2734 | 切换至无候选产物的目标、清理或构建失败后，旧 ELF 路径可能保留，计划还优先使用缓存路径。验证先构建 A 再切至无产物的 B，计划不得引用 A。 |

## 规格审查

MCP build.run 已接入构建，register.write 已传递授权。flash.plan 已有硬件路径，flash.apply 仍禁用。以下为静态发现。

| 优先级 | 位置 | 风险和验收条件 |
|---|---|---|
| P1 | crates/daemon/src/pipe.rs:377–387，crates/live/src/manager.rs:1280–1307 | 消费授权后丢弃获批工具和工作目录，重新查找工具。应比对实际工具、目录和工程脚本，变化时重新确认。 |
| P1 | crates/project/src/build.rs:455–497 | CMake 固定使用 build/<preset>，忽略自定义 binaryDir。找不到 preset 时还会退回默认目标元数据。应验证非默认目录、多个目标及不存在的 preset。 |
| P1 | crates/project/src/build.rs:61 | 构建记录 ID 直接参与路径拼接。诊断和差异查询应只接受合法 ID，读取范围限制在当前构建记录目录。 |
| P1 | crates/project/src/build.rs:561 | 构建缺少超时和输出上限。应以超时和大量输出的测试程序验证任务终止、日志截断、失败状态及旧产物失效。 |

建议先封闭会话生命周期与保存冲突问题，再修复跳转按钮、产物选择和构建一致性。下一轮以模拟探针零写入断言、浏览器交互回归及真实工具链构建记录为验收依据。
