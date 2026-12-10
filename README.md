# JDK Manager（jdk-manager）

> 便携的 Windows JDK 版本管理器 —— 扫出机器上所有 JDK，一键切换 `JAVA_HOME` 和 `PATH`。

- **多路扫描**：环境变量、已知安装目录、注册表、用户自定义目录，四路合并去重
- **一键切换**：改 `JAVA_HOME`（用户级 / 系统级），并清理 `PATH` 里其它 `java.exe` 目录，避免"切换了却不生效"
- **托盘常驻**：托盘菜单直接列出现有 JDK，点一下就切
- **零安装**：Tauri v2 单 exe，便携目录

## 功能

**扫描**

- `JAVA_HOME` / `PATH` 里能解析出的 JDK
- 常见安装位置（`Program Files\Java`、`Program Files\Eclipse Adoptium` 等）
- 注册表里登记的 JDK
- 你自己添加的目录

**识别当前生效的 JDK**

优先级：Junction 链接目标 → 生效的 `JAVA_HOME` → `PATH` 中第一个 `java.exe` 所在目录。
所以就算你手动改过环境或用过链接，也能正确识别。

**切换**

- 写 `JAVA_HOME` 到用户级（`HKCU\Environment`），需要时可写系统级（`HKLM\...\Environment`）
- 重写 `PATH`：移除所有能解析出 `java.exe` 的目录（保留目标自身），再写入新的 `%JAVA_HOME%\bin`
- 切换后新开的终端即生效

**其他**

- 托盘菜单：列出所有 JDK、显示当前项、点击切换、打开主窗口
- 权限检测：写系统级变量需要管理员权限，没权限时明确提示并可「以管理员重启」
- 打开 JDK 所在目录、复制路径

## 技术栈

| 层 | 选型 |
|---|---|
| 桌面壳 | Tauri v2 |
| 后端 | Rust：Windows 注册表 / 环境变量 API、Junction 解析 |
| 前端 | React 19 + TypeScript + Vite |

## 构建

需要 Node 18+、Rust stable、[Tauri 前置依赖](https://tauri.app/start/prerequisites/)：

```bash
npm install
npx tauri dev      # 开发
npx tauri build    # 产出便携 exe
```

## 注意事项

- 修改环境变量会影响新启动的进程；已经开着的终端/IDE 需要重启才能看到新 `JAVA_HOME`。
- 系统级变量需要管理员权限；普通权限下只能改用户级。
- 仅在 Windows 10/11 上验证过。
- exe 未做代码签名，首次运行可能被 SmartScreen 拦一下：点「更多信息」→「仍要运行」。

## 许可

[MIT](LICENSE)
