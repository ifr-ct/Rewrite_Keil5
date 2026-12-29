# Rust MCU Studio 对照 Keil 5 的工作区审查

审查采用当前未提交快照。短期依据《Rust_MCU_Studio_项目规划书》第 5、21、27–28、138–143 行，长期按用户要求对齐 µVision 主要功能。原规划明确暂缓完整编辑器、断点单步和 RTOS 视图，下面将这些列为新增需求。

## 可复现结果

- 浏览器打开本地 IDE，选择 Keil Demo。识别 STM32H723VGTx、Debug 和 Release，Debug 列出 3 个文件。展开 Application，点击 main.c，编辑器为空。切换到 CMake Demo，Debug 列出 2 个文件，点击 main.c 结果相同。两个工程均显示索引 0 文件、0 符号。错误只见于事件日志，内容为 `Path is outside allowed project roots.`。
- 两个示例只有工程元数据，均缺少 main.c。CMake 示例还缺少 CMakeLists.txt。见 `crates/cli/src/ui.rs:160,484`，路径规范化失败和越界共用 403。建议补齐可编译示例，对根内缺失文件显示路径和修复入口，保留越界拒绝。回归用例分别检查存在、缺失、越界和链接越界。
- `mcu build --project examples/cmake_demo --trust --json` 退出码为 0，只打印提示，没有 JSON。见 `crates/cli/src/main.rs:317`。未支持时应返回非零和结构化错误，支持后验证构建失败不会继续使用旧 ELF。
- 本机 `cargo test --workspace --offline --locked` 报告 19 项通过。浏览器 Doctor 显示已找到 UV4，探针数为 0。未运行 UV4 构建、实板烧录或写入。以下风险来自静态检查。

## 规范审查

| 优先级 | 代码位置 | 影响与验收条件 |
|---|---|---|
| P0 | crates/live/src/manager.rs:590–597,725–730 | 调参授权仅核对会话、探针和固件。应绑定获批变量、地址、旧值、新值及写入模式。任一项变化都应拒绝，模拟探针写次数为零。 |
| P0 | crates/live/src/manager.rs:1023–1057,224 | 再次烧录未先撤销旧身份绑定。失败或未校验时仍可能按旧 ELF 识别，且会话留在 Flashing。验证先成功烧录 A，再未校验烧录 B 或中途失败，旧 A 不得获得写权限，会话必须退出烧录态。 |
| P1 | crates/live/src/manager.rs:829–858，crates/daemon/src/pipe.rs:294，crates/engine/src/model.rs:625–640 | 缺少期望值时跳过比对，缺少运行模式时跳过模式限制。要求回读匹配，存在模式限制且模式未知时拒绝。 |
| P1 | crates/cli/src/ui.rs:249–284,461–470,501,585 | 本地 HTTP 请求只解析 Content-Length，工程加载会扩大允许目录。限制来源、校验会话，并按用户确认的工程隔离写权限。不能把只读头文件目录自动变成可写目录。 |

## 规格审查

| 优先级 | 代码位置 | 与规划的差距 |
|---|---|---|
| P0 | crates/cli/src/mcp.rs:412–447，crates/daemon/src/pipe.rs:334–335，crates/live/src/manager.rs:1098–1107 | register.write 仅检查授权 ID 非空，IPC 没有传递授权。保留 SVD 校验，服务端另行绑定可信 SVD、会话、寄存器、掩码和值，原子消费授权。完成前停用此写工具。 |
| P1 | crates/cli/src/mcp.rs:286–299，crates/daemon/src/pipe.rs:310–316 | 工程检查与诊断目录缺少当前工作区约束。用相邻工程及目录链接验证边界。 |
| P1 | crates/cli/src/mcp.rs:345–363 | build.run 接受客户端 trusted 并返回 approved_placeholder。改用本地确认的 Target 或 preset，返回真实构建 ID、退出码、诊断与产物。 |
| P2 | crates/cli/src/mcp.rs:365–403 | MCP 只提供模拟烧录计划，apply 始终拒绝。真实下载后端已存在于 crates/probe/src/probe_rs_backend.rs:281。接通前应明确报告不可用。 |

## 建议开发顺序

1. **可信的工程与构建流程。** 先修 P0、示例与误报。用同一个 STM32 工程验证打开、修改、保存、切换 Target、F7、Rebuild、Clean、双击诊断定位。比较 UV4 和 Studio 的编译参数、排除文件、链接配置、输出路径与 Flash/RAM 占用。切换 Target 后同步更新索引和产物。
2. **下载与调试。** 提供独立的下载、校验、复位运行入口，显示板卡、固件摘要和擦写范围。把“开始调试”拆成 Live 和停核调试两个明确入口。Live 验收要求零停核。停核调试先做断点、继续、单步、调用栈和局部变量，再做反汇编、内存、条件断点、数据观察点和 RTOS 线程。能力按探针和芯片显示。
3. **工程管理。** 补齐新建工程、分组、文件级选项、Pack 安装与版本锁定、RTE 依赖解析。用含未知 XML 节点的工程验证保存后 UV4 仍可打开，未修改的配置保持原样。
4. **VS Code 风格体验。** 沿用已有标签、命令面板、搜索、问题面板和 Git 入口。按当前 Target 生成 compile_commands.json，接入 clangd 做补全、引用、重命名和实时诊断。用同一文件在 Debug 与 Release 下的条件编译差异验收。优先增加未保存离开保护和外部修改冲突提示。
5. **MCP 增强。** 先开放只读能力，包括两次构建的体积差异、符号占用排行、诊断定位、波形区间统计。每个结果携带工程、Target 和构建 ID。写操作共用服务端审批和审计，界面列出旧值、新值、设备及有效期。拒绝、超时、重复执行和更换固件均不得写入。

对照资料包括 Keil 官方手册的[工程构建](https://www.keil.com/support/man/docs/uv4cl/uv4cl_ca_buildproject.htm)、[Flash 菜单](https://www.keil.com/support/man/docs/uv4cl/uv4cl_ui_flash.htm)和[调试窗口](https://www.keil.com/support/man/docs/uv4cl/uv4cl_db_dbg_win_dialogs.htm)。本轮覆盖主要工作流，未逐项认证所有芯片、工具链和调试驱动。
