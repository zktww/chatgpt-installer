import { signing } from './published-release.mjs';

// Each guide has a short directory label, summary, heading, introduction and
// sections. A third section field, when present, is a literal PowerShell example.
const smartScreen = 'https://learn.microsoft.com/en-us/windows/security/operating-system-security/virus-and-threat-protection/microsoft-defender-smartscreen/';
const hashHelp = 'https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/get-filehash';
const windows = 'https://learn.microsoft.com/en-us/windows/win32/appxpkg/troubleshooting';
const openai = 'https://help.openai.com/en/articles/9982051-using-the-chatgpt-windows-app';
const releases = 'https://github.com/zktww/chatgpt-installer/releases';
const deployment = 'https://github.com/zktww/chatgpt-installer/blob/main/docs/enterprise-deployment.md';
const versions = 'https://learn.microsoft.com/en-us/windows/release-health/release-information';
const verify = String.raw`Get-FileHash .\chatgpt-installer.exe -Algorithm SHA256`;
const diagnose = String.raw`.\chatgpt-installer.exe --diagnose --json | ConvertFrom-Json`;
const exportKit = String.raw`.\chatgpt-installer.exe --export-offline --arch=x64 --pkg-dir=D:\Cache --json | ConvertFrom-Json`;
const validate = String.raw`.\deploy.ps1 -Bundle 'C:\IT Kits\ChatGPT' -Arch x64 -ValidateOnly`;
const install = String.raw`.\deploy.ps1 -Bundle 'C:\IT Kits\ChatGPT' -Arch x64 -Scope user`;

export const guides = [
  {
    slug: 'install', related: ['without-store', 'errors', 'smartscreen'],
    zh: {
      label: '首次安装', summary: '选择助手版本，核对文件并完成首次启动',
      title: '在 Windows 10 或 11 上安装 ChatGPT',
      intro: '第一次使用，推荐下载便携版助手。它会为当前电脑匹配 ChatGPT 安装包。两次下载大小不同，约 7 MB 的助手只是第一步。',
      sections: [
        ['检查电脑', '按 Win + R，输入 winver，确认 Windows 10 的内部版本号至少为 19041，或使用 Windows 11。下载和安装都在系统盘时，建议至少留出 4 GB。两种助手 EXE 都是 x64 程序，ARM64 电脑需要能运行 x64 应用。'],
        ['选择便携版或安装向导', '便携版可以直接打开。需要把助手安装到电脑上、以后从开始菜单启动时，选安装向导。两者都需要另行下载 ChatGPT，向导完成后还要打开助手。'],
        ['核对助手文件', '从项目发布页找到同版本的 SHA256SUMS.txt。在下载目录打开 PowerShell，运行下方命令，将 Hash 与便携版文件名所在行比较。若使用向导，请换成实际文件名。' + signing.zh + '来源不明或摘要不符时请勿运行。', verify],
        ['安装并验证', '在目标账户下打开助手，选择「一键安装」。助手会下载通常超过 700 MB 的官方 MSIX 并在本机验签。想逐项查看结果可选「分步安装」。完成后从开始菜单打开 ChatGPT，用自己的账户登录。']
      ],
      sources: [['项目发布文件及校验清单', releases], ['OpenAI 的 Windows 应用说明', openai]]
    },
    en: {
      label: 'First installation', summary: 'Choose a build, verify it and launch the app',
      title: 'How to install ChatGPT on Windows 10 or 11',
      intro: 'For a first install, start with the portable helper. The small EXE downloads a separate ChatGPT package for your PC. Allow time for both downloads.',
      sections: [
        ['Check your PC', 'Press Win + R and enter winver. The helper requires Windows 10 build 19041 or later, or Windows 11. Allow 4 GB if you download and install on the system drive. Both helper builds are x64 and need x64 emulation on ARM64 PCs.'],
        ['Choose portable or setup', 'The portable EXE runs directly. Choose the setup wizard to keep the helper in your Start menu. After setup, open the helper to install ChatGPT itself.'],
        ['Check the helper file', 'Find SHA256SUMS.txt for the same release on GitHub. Open PowerShell in the download folder and compare the Hash below with the portable filename entry. For setup, substitute the actual filename. ' + signing.en + ' Stop if the source is unknown or the hash differs.', verify],
        ['Install and check the result', 'Open the helper as the intended Windows user. Choose Install Now to download and verify the official MSIX, typically over 700 MB. Use Step by step to review each stage. Once complete, open ChatGPT from Start and sign in with your own account.']
      ],
      sources: [['Release files and checksums', releases], ['OpenAI Windows app guide', openai]]
    }
  },
  {
    slug: 'without-store', related: ['offline', 'ltsc'],
    zh: {
      label: '无法使用微软商店', summary: '区分商店连接故障与 Windows 部署限制',
      title: '不用 Microsoft Store，如何安装 Windows 版 ChatGPT？',
      intro: '商店打不开时，可通过助手从 OpenAI 直接下载应用包。能否安装仍取决于 Windows 的部署服务、许可和设备策略。',
      sections: [
        ['先看故障发生在哪一步', '若商店提示 0x80072EFD 或一直等待下载，打开助手的「设置 → 安装诊断」。先看网络连通和 DNS，再看部署服务。如果组织明确限制安装，请先向管理员申请。'],
        ['网络检查通过', '选择「分步安装」，复查系统、磁盘和架构，再下载。助手会自动比对 OpenAI 官方 CDN（persistent.oaistatic.com）与微软商店官方分发源（*.dl.delivery.mp.microsoft.com），选取更高版本的原包并在本机完成验签。'],
        ['只有这台电脑连不上下载源', '在能联网的电脑打开「设置 → 安装包与缓存」，选择目标电脑的架构并仅下载。把 MSIX 和可信的助手带到目标电脑，选择「安装本地包」。若需整机预置，请准备包含授权文件的离线套件。'],
        ['下载完成却无法安装', '若出现 0x80073D01 或 0x80073CFF，换下载渠道通常无助于解决。保存错误码、系统内部版本及部署服务结果交给管理员。请勿关闭签名校验或绕过组织策略。']
      ],
      sources: [['Microsoft 部署错误参考', windows], ['OpenAI 的安装与组织部署说明', openai]]
    },
    en: {
      label: 'Without Microsoft Store', summary: 'Separate Store outages from deployment restrictions',
      title: 'Install ChatGPT without Microsoft Store',
      intro: 'If the Store cannot download the app, the helper can fetch the package directly from OpenAI. Windows still enforces deployment, licensing and device policies.',
      sections: [
        ['Locate the failure', 'For a stalled Store download or 0x80072EFD, open Settings → Diagnostics in the helper. Check network access and DNS first, then deployment services. On a managed device, get approval before using another installation method.'],
        ['If the download source is reachable', 'Choose Step by step and review the system, disk and architecture checks. The helper compares OpenAI CDN (persistent.oaistatic.com) and Microsoft Store delivery (*.dl.delivery.mp.microsoft.com), fetches the newer official MSIX and verifies it locally before continuing.'],
        ['If only this PC cannot connect', 'On a connected computer, use Settings → Packages & Cache to download for the target architecture. Transfer the MSIX and a trusted helper. Choose Local .msix on the destination. For machine provisioning, prepare an offline bundle with a license.'],
        ['If deployment fails after download', 'For 0x80073D01 or 0x80073CFF, send the code, Windows build and deployment check results to IT. Changing the download source rarely helps here. Leave signature checks and organizational controls in place.']
      ],
      sources: [['Microsoft deployment errors', windows], ['OpenAI installation and deployment notes', openai]]
    }
  },
  {
    slug: 'errors', related: ['without-store', 'ltsc'],
    zh: {
      label: '安装错误排查', summary: '查找 0x80073CFD、0x80073D02 等错误码',
      title: 'ChatGPT 安装失败，如何排查 Windows 错误码？',
      intro: '先记下失败阶段和完整错误码。打开「设置 → 安装诊断」查看阻塞项，或在助手目录用 PowerShell 生成诊断结果。处理后重新检测，再决定是否重试。',
      sections: [
        ['收集一次诊断结果', '「预览反馈内容」可以只复制摘要。若需要更多细节，在事件查看器的“应用程序和服务日志 → Microsoft → Windows”中查看 AppXDeployment-Server 对应时间的记录。分享前删去账户名、路径和其他私人信息。', diagnose],
        ['0x80072EFD · 无法连接', '先分辨是微软商店还是助手下载失败。若助手也无法连接，检查 DNS、代理和组织网络是否允许访问官方源。恢复连接后选「继续任务」，保留已有分片。'],
        ['0x80073CFD · 缺少安装条件', '用 winver 确认内部版本，在系统信息中核对架构。若已满足助手要求，仍需检查事件日志中应用包自己的依赖和最低系统版本。'],
        ['0x80073CFF 或 0x80073D01 · 许可与策略', '前者需核查应用许可与旁加载条件，后者表示有策略阻止部署。请管理员确认允许的安装方式。整机预置时还要核对套件中的授权文件。'],
        ['0x80073D02 · 文件正在使用', '保存工作，退出 ChatGPT 及提示中列出的应用，再试一次。若其他账户仍在使用，协调退出时间，避免强制终止进程导致工作丢失。'],
        ['0x800B0109 · 证书链不受信任', '先停止安装，核对包来源、系统时间和证书信任链。如遇企业代理或受管证书，请联系 IT。不要为了通过校验而自行信任未知证书。']
      ],
      sources: [['Microsoft 错误码与事件日志说明', windows]]
    },
    en: {
      label: 'Installation errors', summary: 'Look up 0x80073CFD, 0x80073D02 and other codes',
      title: 'Fix ChatGPT installation errors on Windows',
      intro: 'Note the exact code and which stage failed. Open Settings → Diagnostics, or run the PowerShell command below from the portable helper folder. Recheck after addressing the first blocking item.',
      sections: [
        ['Collect useful evidence', 'Preview feedback to copy just the summary. For more detail, use Event Viewer under Applications and Services Logs → Microsoft → Windows and check AppXDeployment-Server at the time of failure. Remove account names, paths and private data before sharing.', diagnose],
        ['0x80072EFD · Connection failed', 'Identify whether the Store or the helper failed. If both fail, check DNS, proxy settings and access to the official download host with IT. Choose Resume task once connected to keep partial progress.'],
        ['0x80073CFD · Missing prerequisite', 'Check your build with winver and architecture in System Information. Even if the helper runs, review the event log for dependencies or a higher minimum version required by the MSIX.'],
        ['0x80073CFF or 0x80073D01 · License or policy', 'For the first code, check app licensing and sideloading requirements. The second indicates a policy block. Ask IT which method is permitted. For machine provisioning, check the license file in the bundle.'],
        ['0x80073D02 · Resources in use', 'Save work and exit ChatGPT and any other apps named in the message. If someone else is signed in, arrange a time to close the apps together before retrying.'],
        ['0x800B0109 · Untrusted certificate chain', 'Stop installation. Verify the source, system time and certificate trust chain. Ask IT about managed certificates or network inspection. Never add an unknown certificate to make verification pass.']
      ],
      sources: [['Microsoft error codes and event logs', windows]]
    }
  },
  {
    slug: 'offline', related: ['deployment', 'errors'],
    zh: {
      label: '离线安装', summary: '为另一台电脑准备 x64 或 ARM64 安装包',
      title: '下载 ChatGPT MSIX，在另一台电脑离线安装',
      intro: '给一台电脑的当前用户安装，通常只需 MSIX 和助手。若要在多台电脑上预置应用，请导出含授权文件和摘要的完整套件。两种方式都需要一台能联网的准备机。',
      sections: [
        ['确认目标架构', '在目标电脑的「设置 → 系统 → 系统信息」查看系统类型。记录 x64 或 ARM64。首页「仅下载」默认按准备机选择，跨架构请在「设置 → 安装包与缓存」指定目标架构。'],
        ['保存单个 MSIX', '下载并验签后打开下载目录，找到 ChatGPT-x64.msix 或 ChatGPT-arm64.msix。复制已完成的文件和核对过来源的助手。不要把 .part 文件改名当作安装包。'],
        ['需要授权文件时导出套件', '在联网电脑选择导出，或在助手目录执行下方 x64 示例。请按需替换架构和可写入的缓存路径。确认 exit_code 为 0，再复制 path 指向的整个目录，保留 ChatGPT-License.xml 和 SHA256SUMS.txt。', exportKit],
        ['在目标电脑安装', '用目标用户打开助手，选择「安装本地包」或拖入 MSIX。确认架构与签名检查通过后再安装。若提示策略或许可问题，请交由管理员处理。离线安装只解决文件传输，登录和使用 ChatGPT 仍需网络。']
      ],
      sources: [['离线套件文件和命令说明', deployment]]
    },
    en: {
      label: 'Offline installation', summary: 'Prepare an x64 or ARM64 MSIX for another PC',
      title: 'Download a ChatGPT MSIX for offline installation',
      intro: 'For one user, take a verified MSIX and the helper to the destination. For machine provisioning, export a bundle with a license and checksums. Both routes start on a connected PC.',
      sections: [
        ['Identify the destination architecture', 'Check System type under Settings → System → About on the target. Download only on the home screen defaults to the preparation PC. For another architecture, choose x64 or ARM64 under Settings → Packages & Cache.'],
        ['Save a single MSIX', 'After verification, open the download folder. Copy ChatGPT-x64.msix or ChatGPT-arm64.msix with a trusted helper. Files ending in .part are unfinished and cannot be installed by renaming them.'],
        ['Export a bundle when a license is needed', 'Use Export on the connected PC or run this x64 example from the helper folder. Adjust the architecture and writable cache path. Confirm exit_code is 0 and copy the entire directory in path, including ChatGPT-License.xml and SHA256SUMS.txt.', exportKit],
        ['Install on the destination', 'Open the helper as the intended user and choose Local .msix or drop the file into the window. Review the architecture and signature checks before installing. Ask IT about any policy or license failure. Signing in and using ChatGPT still require a connection.']
      ],
      sources: [['Offline bundle files and commands', deployment + '#english-deployment-notes']]
    }
  },
  {
    slug: 'ltsc', related: ['without-store', 'deployment'],
    zh: {
      label: 'Windows LTSC', summary: '检查系统内部版本与 AppX 部署服务',
      title: 'Windows LTSC 能安装 ChatGPT 吗？',
      intro: '先看系统内部版本，再检查部署组件。没有微软商店的 LTSC 电脑也可能支持 MSIX，但仅凭 LTSC 名称无法判断。',
      sections: [
        ['比较版本号', '运行 winver。本助手要求 Windows 10 内部版本 19041 或更高。LTSC 2019 的 17763 低于该要求，建议联系管理员评估系统升级。LTSC 2021 的 19044 满足助手版本门槛，还要检查应用包本身的要求。'],
        ['确认组件是否可用', '在 Windows PowerShell 运行以下只读命令。若服务不存在或启动类型为 Disabled，请管理员核对系统映像。Stopped 可能只是尚未按需启动，不要仅凭这一项修改服务。', 'Get-Service AppXSvc, ClipSVC | Select-Object Name, Status, StartType'],
        ['检查组织策略', '用「设置 → 安装诊断」检查部署策略、PowerShell 和签名组件。若设备禁止旁加载或缺少必要组件，应使用管理员批准的系统映像和软件渠道。'],
        ['从小范围试装开始', '确认策略允许后，先在一台同版本电脑选「分步安装」。记录版本、架构和错误码。安装完成后用实际使用者的账户登录，确认开始菜单可以启动 ChatGPT。']
      ],
      sources: [['Microsoft Windows 10 版本记录', versions], ['部署日志与错误码', windows]]
    },
    en: {
      label: 'Windows LTSC', summary: 'Check the build number and AppX services',
      title: 'Can I install ChatGPT on Windows LTSC?',
      intro: 'Start with the OS build, then check the deployment components. A PC without the Store may still support MSIX. The LTSC name alone does not establish compatibility.',
      sections: [
        ['Compare Windows builds', 'Run winver. This helper requires build 19041 or later. LTSC 2019 uses 17763, so discuss a supported upgrade with IT. LTSC 2021 uses 19044 and clears this first check. The app package can have additional requirements.'],
        ['Inspect deployment services', 'Run this read-only query in Windows PowerShell. Ask IT to review the image if a service is missing or Disabled. Stopped alone can indicate a service that has yet to start on demand.', 'Get-Service AppXSvc, ClipSVC | Select-Object Name, Status, StartType'],
        ['Check device policy', 'Open Settings → Diagnostics to check deployment policy, PowerShell and signing components. If sideloading is restricted or components are missing, use the software channel and Windows image approved by IT.'],
        ['Pilot on a matching PC', 'With approval, use Step by step on a PC with the same build. Record the OS, architecture and any error code. After deployment, sign in as the intended user and verify ChatGPT opens from Start.']
      ],
      sources: [['Microsoft Windows 10 release history', versions], ['Deployment logs and errors', windows]]
    }
  },
  {
    slug: 'update', related: ['smartscreen', 'errors', 'offline'],
    zh: {
      label: '更新 ChatGPT', summary: '手动检查、定时提醒与助手自身升级',
      title: '如何更新 Windows 版 ChatGPT？',
      intro: '助手首页显示的是 ChatGPT 应用版本。安装助手本身有独立的版本号和发布文件。更新助手不会替你完成 ChatGPT 的更新。',
      sections: [
        ['立即检查', '使用平时运行 ChatGPT 的 Windows 账户打开助手，选择「检查更新」。出现「一键更新」时先保存工作。确认安装完成后重开助手，核对本机版本。原位更新不主动清理数据，可能需要重新登录。'],
        ['为什么需要重新检查更新？', '下载期间，商店可能已更新了本机应用。如果安装状态发生变化，选择「重新检查更新」。助手会保留安装包并重新查版。如果已是同一版本，可直接退出。'],
        ['只想知道有没有新版', '在便携版目录执行下方命令。退出码 0 表示已确认是最新版本，10 表示有新版或尚未安装，1 表示无法确认或检查失败。结合 installed 字段区分首次安装与升级。', String.raw`.\chatgpt-installer.exe --check --json | ConvertFrom-Json`],
        ['设置定时提醒', '在「设置 → ChatGPT 自动更新」选择仅提醒或自动下载安装，周期可选 1、3、7 天。定时更新默认关闭。担心中断工作时可选仅提醒，在方便的时间手动确认。'],
        ['升级安装助手', '打开「设置 → 安装助手新版提醒」，对照当前版本和发布页。便携版请下载 chatgpt-installer.exe，安装向导版请选择文件名以 _x64-setup.exe 结尾的程序。核对同版 SHA256SUMS.txt 后退出旧助手，再替换便携版文件或运行安装向导。无需卸载 ChatGPT。']
      ],
      sources: [['助手版本记录与校验清单', releases]]
    },
    en: {
      label: 'Update ChatGPT', summary: 'Manual checks, reminders and helper releases',
      title: 'How to update ChatGPT on Windows',
      intro: 'The version on the home screen belongs to the ChatGPT app. The installer has its own release number. Updating the helper alone leaves ChatGPT unchanged.',
      sections: [
        ['Check now', 'Open the helper as your usual Windows user and choose Check Now. Save work before choosing Update Now. Reopen the helper to check the installed version. In-place updates preserve app data by design, but you may need to sign in again.'],
        ['Why check again?', 'The Store may have updated ChatGPT while the package was downloading. If the installation changed, choose Check for updates again. The helper keeps your download and checks the version again. If the versions match, you can exit.'],
        ['Check without installing', 'Run this in the portable helper folder. Exit code 0 means current, 10 means an update or first install is available, and 1 means the check failed or could not confirm the version. Use installed to distinguish a new install from an upgrade.', String.raw`.\chatgpt-installer.exe --check --json | ConvertFrom-Json`],
        ['Schedule reminders', 'Open Settings → ChatGPT Auto-Update. Choose reminders or automatic installation every 1, 3 or 7 days. Scheduling starts off. Choose reminders to control when updates run.'],
        ['Upgrade the helper separately', 'Check Settings → Installer Update Alerts and find the matching release on GitHub. Choose chatgpt-installer.exe for portable use, or the file ending in _x64-setup.exe for an installed copy. Compare the checksum, close the helper, then replace the portable file or run setup. Leave ChatGPT installed.']
      ],
      sources: [['Installer releases and checksums', releases]]
    }
  },
  {
    slug: 'deployment', related: ['offline', 'update'],
    zh: {
      label: '企业部署', summary: '在受管电脑上验证套件并分批静默安装',
      title: '在多台 Windows 电脑上静默部署 ChatGPT',
      intro: 'IT 可以用现有终端管理工具或登录脚本运行助手。先用少量电脑试点，再分组下发。助手只在本机部署应用，账户、订阅和访问控制由组织另行管理。',
      sections: [
        ['准备可信文件', '按架构导出离线套件。将核对过来源的便携版助手和项目的 deploy.ps1 放在同一目录。以下示例假设 x64 套件在 C:\\IT Kits\\ChatGPT。请替换为实际路径，并在组织允许的 PowerShell 环境运行。'],
        ['先验证传输', '使用 -ValidateOnly 检查 MSIX 和授权文件的摘要。清单应来自受控来源。此步骤不会安装，实际执行时助手还会核对签名、身份和架构。', validate],
        ['按账户或整机选择范围', '下方命令需要在目标用户会话中运行。若需整机预置，由管理员将 -Scope user 改成 -Scope machine。预置完成后仍需用目标用户登录，确认应用注册和启动。', install],
        ['决定是否继续下发', '阅读 JSON 中的 exit_code 和 status。0 表示成功或已是同版，1 需要排查失败原因，2 需要用户或管理员介入。遇到报错先暂停后续批次，保留套件，核对实际安装状态，再检查脱敏日志。']
      ],
      sources: [['企业部署完整说明', deployment], ['检查 deploy.ps1 源码', 'https://github.com/zktww/chatgpt-installer/blob/main/scripts/deploy.ps1']]
    },
    en: {
      label: 'Managed deployment', summary: 'Validate bundles and pilot silent installs',
      title: 'Deploy ChatGPT silently on managed Windows PCs',
      intro: 'Use a login script or your existing device manager to run the helper locally. Pilot a small group before expanding. Your organization manages user accounts, subscriptions and access separately.',
      sections: [
        ['Prepare trusted files', 'Export a bundle for each architecture. Place the verified portable helper beside the project’s deploy.ps1 script. The examples use an x64 bundle under C:\\IT Kits\\ChatGPT. Adjust the path and run from the script folder in an approved PowerShell environment.'],
        ['Check the transfer first', 'Use -ValidateOnly to compare the MSIX and license with a trusted checksum list. This leaves the device unchanged. Actual installation also checks the package signature, identity and architecture.', validate],
        ['Select a scope', 'Run this command in the intended user session. For machine provisioning, an administrator can replace -Scope user with -Scope machine. After provisioning, sign in as the intended user and confirm registration and launch.', install],
        ['Decide whether to expand', 'Read exit_code and status in the JSON result. Zero means success or already current. Investigate failures returning 1. Code 2 requires user or administrator action. Pause rollout on errors, preserve the bundle and check actual installation state before reviewing redacted logs.']
      ],
      sources: [['Deployment guide', deployment + '#english-deployment-notes'], ['Review deploy.ps1', 'https://github.com/zktww/chatgpt-installer/blob/main/scripts/deploy.ps1']]
    }
  },
  {
    slug: 'smartscreen', related: ['install', 'update'],
    zh: {
      label: 'SmartScreen 提示', summary: '核对助手来源、文件名和 SHA-256',
      title: '下载 ChatGPT 安装助手时，Windows 提示未知发布者怎么办？',
      intro: '先不要运行文件。SmartScreen 会参考应用信誉等信息。' + signing.zh + '核对下载来源和文件摘要后再决定是否继续。',
      sections: [
        ['核对来源和版本', '从项目官网或 zktww/chatgpt-installer 的 GitHub Releases 下载。找到同一版本的 SHA256SUMS.txt。若安装包来自转发链接，请先在项目发布页核对来源。'],
        ['计算文件摘要', '在下载目录打开 PowerShell，运行下方命令。若下载的是安装向导，将文件名替换为该版本实际的 _x64-setup.exe 文件名。', verify],
        ['逐项比对', '对照清单中同名文件，核对全部 64 位十六进制字符。摘要一致只能确认文件与该清单匹配，不能代替发布者签名。来源不明、摘要不符或系统明确报告威胁时请停止运行。'],
        ['受管理的电脑', '如果公司策略阻止运行，请将版本号、发布页链接和校验结果交给管理员审核。保留 SmartScreen 和防病毒保护。助手后续对 ChatGPT 的 MSIX 验签属于另一项检查。']
      ],
      sources: [['GitHub 发布文件及校验清单', releases], ['Microsoft Defender SmartScreen', smartScreen], ['PowerShell Get-FileHash', hashHelp]]
    },
    en: {
      label: 'SmartScreen warnings', summary: 'Check the source, filename and SHA-256 hash',
      title: 'Why does Windows show an unknown publisher for ChatGPT Installer?',
      intro: 'Pause before running the file. SmartScreen considers application reputation. ' + signing.en + ' Check the source and checksum before deciding whether to proceed.',
      sections: [
        ['Find the original release', 'Use the project website or the zktww/chatgpt-installer GitHub Releases page. Find SHA256SUMS.txt for the exact version you downloaded. Check forwarded links against the project release page.'],
        ['Calculate the checksum', 'Open PowerShell in the download folder. For the setup wizard, substitute the actual filename ending in _x64-setup.exe.', verify],
        ['Compare the entire hash', 'Compare all 64 hexadecimal characters with the line for that filename. A match ties the file to that checksum list. It does not authenticate the publisher. Stop if the source is unclear, the hash differs, or Windows reports a threat.'],
        ['On managed PCs', 'If policy blocks the file, give IT the version, release link and checksum for review. Keep SmartScreen and antivirus protection enabled. The helper verifies the ChatGPT MSIX separately.']
      ],
      sources: [['GitHub releases and checksums', releases], ['Microsoft Defender SmartScreen', smartScreen], ['PowerShell Get-FileHash', hashHelp]]
    }
  }
];
