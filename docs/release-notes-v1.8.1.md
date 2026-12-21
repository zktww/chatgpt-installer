# ChatGPT 安装助手 v1.8.1

本次更新改进了断网续传、暂停下载和一键更新。经常使用助手更新 ChatGPT、在网络不稳定的环境中下载或管理多台电脑的用户，建议升级。已安装的 ChatGPT 可以继续使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/chatgpt-installer_1.8.1_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/SHA256SUMS.txt)

## 主要修复

- **暂停时保留文件**。如果按下暂停时恰好下载完成，助手会等你选择「验证安装包」后再继续。
- **减少重复下载**。连接短暂中断或切换下载方式时，尽量保留可复用的分片。「仅下载」续传时，已确认可复用的部分不再重复占用磁盘空间预算。源文件发生变化时仍可能需要重新下载。
- **安装前复查版本**。如果商店已装好同一版本，一键安装会跳过重复安装。更新包版本或本机安装状态与预期不符时，助手会停止自动安装，保留文件供你复查。
- **明确安装范围**。用另一个管理员账户提权时，助手会先询问是否为所有用户预置 ChatGPT。只想为自己安装时，请退出并用原账户重新打开。
- **自动化部署**。安装命令请使用 `--install --silent`。参数冲突或缺少静默标志会返回 `BAD_ARGS`。已安装 ChatGPT 但无法确认在线更新时，静默安装会返回 `UPDATE_UNCONFIRMED`。详见[部署指南](https://github.com/zktww/chatgpt-installer/blob/v1.8.1/docs/enterprise-deployment.md)。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，退出旧助手后替换 EXE。安装向导版可直接运行新版安装程序。

## English

This patch improves download recovery and update checks. We recommend it if you regularly update ChatGPT, download over unreliable connections, or manage multiple PCs. You can leave ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/chatgpt-installer_1.8.1_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.8.1/SHA256SUMS.txt)

- **Pause at completion.** If a download finishes as you pause it, the helper saves the file and waits for you to select **Verify Package**.
- **Resume interrupted downloads.** The helper keeps reusable segments through brief outages and connection fallback. In Download only mode, the disk space check credits verified progress. A changed source file may require a fresh download.
- **Check versions before installing.** Install Now skips a duplicate install if the Store already installed the same version. If the package or installed version differs from the expected update, the helper stops automatic installation and keeps the package for review.
- **Confirm installation scope.** When you use a different administrator account, the helper asks before provisioning ChatGPT for everyone on the PC. For a personal installation, exit and reopen the helper as the original user.
- **Check deployment scripts.** Use `--install --silent`. Conflicting commands or a missing silent flag return `BAD_ARGS`. For an existing installation, an unconfirmed online update returns `UPDATE_UNCONFIRMED` in silent mode. See the [deployment guide](https://github.com/zktww/chatgpt-installer/blob/v1.8.1/docs/enterprise-deployment.md).

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.8.0...v1.8.1)
