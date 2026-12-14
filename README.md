# 轻写 · QuillDock

随时呼出的纯文本编辑小窗，适合写多行提示词、命令和代码。macOS 使用 AppKit，Windows 使用 Win32。两端共用本地语法高亮模块。

## 使用

macOS 13 及以上版本打开 `QuillDock.app`。Windows 10 1607 及以上版本和 Windows 11 运行与设备架构对应的 `.exe`。程序不会自行添加开机启动项。

| 操作 | macOS | Windows |
| --- | --- | --- |
| 全局呼出或收起 | Control + Shift + 空格 | Ctrl + Shift + 空格 |
| 选择高亮语言 | ⌘⇧L | Ctrl+Shift+L |
| 复制所选文字 | ⌘C | Ctrl+C |
| 复制全文并收起 | ⌘Enter | Ctrl+Enter |
| 收起并保持剪贴板不变 | Esc 或 ⌘W | Esc 或 Ctrl+W |
| 调整字号 | ⌘ 与 =、- 或 0 | Ctrl 与 =、- 或 0 |
| 清空编辑框 | ⌘A 后按退格 | Ctrl+A 后按退格 |

窗口左下角显示当前全局快捷键，点击可从四组预设中选择。快捷键注册失败时会尝试其他组合。单击菜单栏或系统托盘里的笔形图标可以打开窗口，右键单击可以更换快捷键或退出。

关闭窗口只会收起，重新打开继续编辑。**退出进程会丢弃正文。** 已复制到系统剪贴板的内容仍由系统及用户的剪贴板工具管理。程序只保存快捷键偏好，Mac 还会记住窗口位置和大小。没有网络请求、草稿库、历史记录或自动粘贴。

## 代码高亮

默认使用自动模式。直接输入代码时，会根据常见关键字和标点推断语言。写说明时，可以用单个反引号标出行内代码。包含 Markdown 围栏时，编辑器优先按代码块里的语言着色，保留块外的说明文字。支持三个或更多反引号或波浪号。

下面这段文字可直接放进编辑器试用。

~~~~markdown
请对照这两种实现，检查空数组时返回的结果。

```ts
const total = (items: number[]) => items.reduce((a, b) => a + b, 0)
```

```python
def total(items):
    return sum(items)
```
~~~~

点击底栏的 **自动**，可以指定整篇文本的语言，也可以选择 **纯文本** 关闭高亮。下次启动会回到自动模式。支持 JavaScript / TypeScript、Python、Go、Rust、Swift、C / C++、Java / C#、Shell、SQL、JSON、YAML、HTML 和 CSS。

高亮使用轻量的词法规则。短片段和复杂嵌套语法可能识别不准，使用语言标记或手选语言可以减少误判。高亮不会改写正文，复制时不会带上颜色或富文本格式。反引号等原文字符会保留。

## 开发

### macOS

需要 Xcode 或带有目标架构工具链的 Command Line Tools。

- `./script/build_and_run.sh --build` 生成通用版 `dist/QuillDock.app`，并验证临时签名。
- `./script/build_and_run.sh` 构建本机架构并重启项目内的开发实例。该实例的临时文字会丢失。
- `./script/build_and_run.sh --test` 使用独立测试应用和剪贴板验证窗口、快捷键、撤销、长文本、高亮和滚动。测试窗口会短暂获得焦点，日志和截图位于 `.build/`。

### Windows

使用系统的 Unicode 多行 EDIT 控件，按可见区域绘制高亮，保留原生选区、输入法和撤销行为。

- 在 Visual Studio 2022 的目标架构开发者命令提示符中运行 `script\build-windows.cmd`，需要 C++ 桌面工具和 Windows SDK。
- 在 Bash 中用 Zig 0.13 交叉编译，执行 `./script/windows.sh x86_64 aarch64`。环境变量 `ZIG` 可以指定 Zig 的绝对路径。资源编译优先使用 MinGW windres，找不到时使用 zig rc。若 zig rc 不支持当前主机 SDK，可在 windows 目录用 `x86_64-w64-mingw32-windres -O res quill.rc quill.res` 生成资源，再把 `QUILL_RES_FILE` 指向该文件的绝对路径。
- 输出目录为 `dist/`，产物分别为 `QuillDock-x64.exe` 和 `QuillDock-arm64.exe`。

### 测试

运行 `./script/check-syntax.sh` 会使用支持 AddressSanitizer 和 UndefinedBehaviorSanitizer 的 C17 编译器验证共享词法模块。

要运行 Windows 界面测试，在独立的 Xvfb 桌面中启动 Openbox 和全新 Wine 前缀的 x64 应用。保持默认浅色主题和默认快捷键，使编辑器位于前台。安装 Python 3、xdotool、xclip、ImageMagick 和中文字体后，把 `QUILLDOCK_TEST_DISPLAY` 设为测试显示器编号，如 `:99`，再执行 `./script/check-wine.sh`。脚本会替换该测试桌面的剪贴板与编辑区内容，比对长文本和界面颜色。

## 许可证

[MIT License](LICENSE)
