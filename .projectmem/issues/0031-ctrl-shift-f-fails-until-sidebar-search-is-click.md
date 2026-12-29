# #0031 Ctrl+Shift+F fails until sidebar Search is clicked once.

- 2026-12-27T18:08:17Z `issue`: Ctrl+Shift+F fails until sidebar Search is clicked once.
- 2026-12-27T18:10:16Z `attempt`: Capture Ctrl+Shift+F before vendor scripts and execute edit.findInFiles on DOMContentLoaded. (worked)
- 2026-12-27T18:10:20Z `fix`: frontend/test-find-startup.cjs failed with delayed Monaco before startup capture and passed after in Chrome, including Escape, reopen and click.
