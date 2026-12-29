# 第四轮审查 · 工程切换与设备操作

仓库尚无 HEAD。本轮以暂存区为参考，检查当前工作区及新增桌面外壳，对照[第三轮](keil5-review-3.md)与[桌面交互约定](desktop-shell.md)。以下风险来自代码路径，未在用户工程上尝试丢弃修改或执行下载。

## Standards

1. **P0 · 切换工程丢失未保存编辑**。frontend/src/project/project.ts:413–436 在请求新工程前销毁所有模型。frontend/src/core/workspaceMemory.ts:62 只保存路径。打开失败时旧工程还在，编辑内容已丢失。先校验目标，再统一处理保存、放弃、取消。用临时工程改一行，分别切到无效工程、取消切换、模拟保存失败，三种情况均须保留原文本和修改标记。
2. **P1 · 工程与设备会话错配**。project.ts:453–475 更新产物并恢复 Watch，frontend/src/debug/live.ts:848–869 仍使用原 activeSession。两工程含同名变量时可能展示旧固件的值。切换前应结束会话或取消切换。用两个不同构建 ID、同名变量的模拟固件验证不再向旧会话发请求。
3. **P1 · 窗口关闭保护不完整**。frontend/src/main.ts:230–235 只检查未保存编辑，crates/desktop/src/main.rs 未拦截关闭。按 desktop-shell.md 第 57 行，在无未保存文件但有构建或调试时也应支持取消关闭，并说明设备状态。
4. **维护建议 · 重复关闭逻辑**。frontend/src/editor/tabs.ts:133–141、405–426 和工程切换各自处理标签清理。建议复用同一未保存检查，覆盖批量关闭及中途取消。

## Spec

1. **P0 · F8 跳过下载确认**。desktop-shell.md 第 52 行要求 F8 仅打开确认。frontend/src/commands/registerAll.ts:141,277 直接调用 executeFlashDownload。project.ts:819,870 的 UV4 和探针分支均传入 confirm=true。配置完整时可能误烧录。用模拟后端验证 F8 和工具栏先展示目标、探针、产物与擦写范围，取消时下载请求数为零，明确确认后只提交一次。
2. **P1 · 读取失败显示为运行**。crates/live/src/manager.rs:2675 将复位后的停核查询错误映射为 false。按第 55 行，模拟断连应显示未知并禁止写入，不能据此判为运行。
3. **P1 · 复位后断点可能失效**。manager.rs:2660–2674 忽略硬件断点重绑结果，快照仍使用已登记断点。按第 54 行，注入单个重绑失败时应标记该断点及原因，其他成功断点保持有效。
4. **P1 · Live 操作缺少影响提示**。frontend/src/debug/live.ts:1579–1592、1644–1649、1836–1838 可直接暂停或复位。按第 53 行，首次从不停机观察转入停核控制前，应明确说明对目标执行的影响。

## 实测与测试可靠性

- TypeScript 类型检查通过。浏览器加载 WheelLeg_V2.0，显示 92 个文件。左栏拉宽 60 px，底栏拉高 50 px，双击恢复默认布局。工程搜索按钮、Escape、Ctrl+Alt+F 重开正常。调试菜单包含不停机和停机两种模式。未连接真机、未烧录、未启动原生 Tauri 窗口。
- cargo test --workspace --locked --offline 在 crates/cli/tests/ui_server.rs:955 失败。scatter_a 写入 1234，返回 4。该用例刚执行 Reset & Run，crates/probe/src/sim.rs:331,415 在运行中周期性覆盖该变量，存在时序竞争。不能据此断言底层写入失败。应改用稳定变量或停核后验证，另测运行中读回不同的提示。manager.rs:2626 与 live.ts:607 当前仍记录 ok，建议区分请求完成与读回一致。
- 失败断言跳过 ui_server.rs:1133 的子进程清理，实测锁住 mcu.exe，下一次构建报 os error 5。已关闭本轮遗留进程。建议用 Drop 保证失败路径清理。单独运行排除 mcu-cli 的工作区测试，42 项通过。

规范审查共 3 项风险和 1 项维护建议，首要问题为编辑丢失。需求审查共 4 项偏差，首要问题为 F8 跳过确认。
