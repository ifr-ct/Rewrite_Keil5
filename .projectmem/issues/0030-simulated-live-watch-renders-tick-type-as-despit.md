# #0030 Simulated Live Watch renders tick Type as ? despite 32-bit DWARF symbol. Confirmed in browser after several sample updates.

- 2026-12-27T15:26:56Z `issue`: Simulated Live Watch renders tick Type as ? despite 32-bit DWARF symbol. Confirmed in browser after several sample updates. [frontend/src/debug/live.ts]
- 2026-12-27T15:39:24Z `attempt`: 手动添加 Live Watch 变量时通过 watchSymbol 查询类型。TypeScript 检查和 52 项工作区测试通过，待模拟验证。 (partial)
- 2026-12-27T15:40:40Z `fix`: 浏览器实测 sim-ide 只读连接，手动添加 tick，Live Watch 1 正确显示 u32。
