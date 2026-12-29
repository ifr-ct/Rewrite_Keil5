# #0028 At 1280x720 the IDE toolbar truncates Debug target and project path. Same named main.c tabs lack distinguishing project names.

- 2026-12-27T14:48:21Z `issue`: At 1280x720 the IDE toolbar truncates Debug target and project path. Same named main.c tabs lack distinguishing project names. [crates/cli/ui/index.html:175]
- 2026-12-27T15:40:46Z `attempt`: 精简重复工程控件，保留左上第二个打开工程按钮。1280×720 浏览器检查通过，左右和上下拖动后双击均恢复默认尺寸。 (worked)
- 2026-12-27T15:40:52Z `fix`: 工具栏取消路径与预设，Target 单独排列，同名标签增加区分信息。浏览器确认 1280×720 工具栏完整，工作区 52 项测试通过。
