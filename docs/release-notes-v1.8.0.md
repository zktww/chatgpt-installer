# ChatGPT 安装助手 v1.8.0

**首次使用推荐下载 [便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/chatgpt-installer.exe)。** 双击即可运行助手。想把助手保留在开始菜单中，可选 [安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/chatgpt-installer_1.8.0_x64-setup.exe)。两者任选其一。ChatGPT 桌面应用由助手另行从 OpenAI 下载，也可以使用已有的官方 MSIX 文件。

## 主要更新

- **一键安装与仅下载**。在首页直接安装或更新。选择「仅下载」会保留通过校验的安装包，不执行安装。可在「安装包与缓存」中为另一台 x64 或 ARM64 电脑准备文件。
- **断点恢复**。重连时显示重试倒计时和可复用的下载进度。多连接异常时可切换为单连接，源文件变化时会说明为何需要重新下载。
- **安装诊断**。优先展示未通过项和提醒，支持重新检测。反馈默认只包含问题摘要，日志可选，复制前可以预览和编辑。
- **更新和卸载保护**。定时更新只在确认存在更高版本时安装，并复查当前用户的注册状态。卸载失败或取消提权后，再次尝试需要重新确认，清除数据选项默认关闭。
- **离线部署**。管理员可使用 `--export-offline` 导出安装包、授权文件和校验清单。显式指定用户或整机范围时，可跳过已确认的同版本部署。详见[部署指南](https://github.com/zktww/chatgpt-installer/blob/v1.8.0/docs/enterprise-deployment.md)。

升级便携版时，先退出旧助手，再替换 EXE。安装向导版可运行新版安装程序。无需卸载 ChatGPT。可用 [SHA256SUMS.txt](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/SHA256SUMS.txt) 核对下载文件。

## English

Choose the [portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/chatgpt-installer.exe) to run it directly, or the [setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/chatgpt-installer_1.8.0_x64-setup.exe) to keep it in the Start menu. The helper downloads the ChatGPT desktop app separately from OpenAI and also accepts an official local MSIX.

- Install or update in one click. **Download only** verifies and saves the package without installing it. Prepare x64 or ARM64 packages for another device.
- See retry countdowns and reusable progress during interruptions. Downloads can fall back to a single connection.
- Review blockers and warnings first in **Diagnostics**. Edit the feedback preview before copying. Logs are optional.
- Scheduled updates require a confirmed newer version and recheck the current user's registration. Retrying an uninstall requires fresh confirmation, with data deletion unchecked.
- Export offline bundles with `--export-offline`. Explicit user and machine scopes can skip a verified same-version deployment. See the [deployment guide](https://github.com/zktww/chatgpt-installer/blob/v1.8.0/docs/enterprise-deployment.md).

To upgrade, close the old portable helper and replace its EXE, or run the new setup wizard. You can keep ChatGPT installed. Check your download against [SHA256SUMS.txt](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/SHA256SUMS.txt).

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.7.3...v1.8.0)
