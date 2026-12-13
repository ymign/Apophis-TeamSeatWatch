# 启动 TeamSeatWatch

[返回项目首页](../README.md) · 简体中文 / [English](deployment.en.md)

这条路线适用于 **Linux x86_64 单机**。先准备 Docker Engine（含 Compose）、Python 3、OpenSSL，并确认当前用户可以运行 Docker。

## 1. 启动

```bash
git clone https://github.com/xft0202/Apophis-TeamSeatWatch.git
cd Apophis-TeamSeatWatch
python3 deploy/manage.py start
```

第一次会下载构建依赖，请等待构建完成。按提示设置至少 **12 个字符**的管理员密码，输入时不回显。出现 **“已就绪 / Ready”** 后，安装完成。

启动工具会准备数据库、加密资料、证书和两个访问入口；再次运行会沿用已有数据与管理员。安装资料默认放在 `~/.local/share/apophis-teamseatwatch`，独立于源码。已有手工安装应先保留原备份；此入口创建独立安装，不自动接管旧容器或导入旧数据。

## 2. 打开工作台

把启动结果中的 `installation/tls/authority/ca.crt` 导入浏览器或系统的受信任根证书存储。只导入 `.crt` 证书。

| 入口 | 地址 | 首次操作 |
| --- | --- | --- |
| 管理工作台 | `https://localhost:18443/owner/` | 使用 `owner` 和刚设置的密码登录 |
| 用户兑换 | `https://localhost:18444/redeem/` | 输入卡密进行兑换或 401 找回 |

进入管理端后，先在“代理管理”选择直连或配置可用代理，再按[首页的使用流程](../README.md#workflow)准备账号、空间和批次。启动完成表示服务可用；真实账号接入结果会在操作时显示。

“开始操作”默认使用普通席位，按长期使用创建批次，无需填写清退时间。

个人使用流程为：在账号管理批量导入子号 → 开始操作中选择母号并连接、发现空间 → 勾选已导入账号（支持跨批次选择） → 发送邀请 → 一键接受邀请并加入 → 一键授予所有者。接受邀请使用子号的网页登录会话，不执行 Codex OAuth 授权，不生成 RT 或卡密。授予权限由母号执行，母号必须是该空间的所有者。入群与角色变更均通过成员列表核对结果。

所有者授权后后台自动核对成员身份。平台更新延迟或成员读取暂时失败时，会按 2、4、8、15、30 秒的间隔继续只读核对，页面显示“正在自动确认权限”，无需反复点击同步。同一空间的授权请求依次执行；核对进度保存在数据库中，重启不会重新发送已经发出的角色变更。多次核对仍无结果时保留“待核对”，平台明确拒绝则显示对应失败原因。同步成功使用绿色提示。

发送邀请和接受邀请也会在后台持续核对，完整名单暂未出现目标账号时不会立即判定失败。同一空间的邀请依次发送，等待确认期间释放并发额度；不同空间可同时处理。发送前的临时读取失败、网页登录的临时网络错误会退避重试。已发送但结果不确定的邀请或接受请求只核对，不自动重发；已确认申请加入时，重启可继续尚未发送的接受步骤。成员身份确认后即显示入群成功，不依赖残留邀请是否及时消失。页面自动刷新各阶段的进度，辅助信息读取失败不会阻塞进度展示。

发送邀请、接受邀请、授予所有者及本轮结果的每个账号行均有“日志”按钮，可查看该账号在当前执行批次中的阶段时间、HTTP 状态、耗时、尝试次数、重试安排、入群事实、诊断码及追踪编号。第一页每 3 秒自动刷新，支持复制全部记录和下载文本。日志保留最近 7 天，历史任务展示已有记录；后续任务会保存更完整的网页登录、请求回执和成员核对信息。日志不会返回密码、验证码、令牌或原始响应正文，打开日志只读取本地记录，不触发邀请、入群或授权。

邀请已确认的账号立即标记为已占用，后续入群失败也不会释放给其他空间。选择邀请账号时自动过滤已邀请、已加入和正在处理的账号，可勾选“显示已分配账号”查看它们的空间与执行批次。账号管理和批次管理同时显示来源批次、所属空间及状态。

操作页默认任务并发为 3，并受系统并发上限限制。邀请已确认后，若 OAuth 提示需要手机号验证，须先登录对应账号，在 OpenAI 官方页面完成验证；网页登录会话失效时，可在账号管理重新获取 AT 后重试。

<details>
<summary><strong>Windows：双击 BAT 启动</strong></summary>

Windows x64 用户安装 Windows 版 Python 3（加入 PATH）和 Docker Desktop，使用 Linux 容器模式。脚本直接调用 Windows 的 Docker 命令，无需安装 Ubuntu，也无需开启发行版的 WSL 集成或 Docker 主机网络功能。Docker Desktop 自身仍需使用 WSL2 或 Hyper-V 后端运行 Linux 容器；如希望完全不使用 WSL2，需系统支持 Hyper-V，并在 Docker Desktop 中切换到 Hyper-V 后端。

双击项目根目录的 `start.bat`。脚本检查 Docker，必要时启动已安装的 Docker Desktop，然后构建镜像、在容器内生成证书并完成安装；首次启动按提示设置管理员密码。启动完成后使用上面的两个入口，并按安装工具输出的路径导入 CA 证书。安装资料保存在 `%LOCALAPPDATA%\Apophis-TeamSeatWatch`，数据库保存在 Docker 命名卷中。

命令行也可运行 `start.bat --check` 检查环境，或使用 `start.bat status`、`start.bat logs`、`start.bat stop`、`start.bat start --build` 维护同一安装。运行 `start.bat --help` 查看用法；`--check` 不启动 Docker Desktop 或应用服务。

`--data-dir` 使用 Windows 路径，例如 `start.bat start --data-dir "D:\TeamSeatWatch 数据"`；后续维护需始终传入相同目录。Windows 与原 Linux 安装使用独立的配置和 Compose 项目，不会自动接管旧安装。如果 Docker Desktop 长时间停留在启动引擎界面，先运行 `docker info` 确认引擎状态；项目脚本不能替代 Docker 引擎自身的启动。

</details>

<details>
<summary><strong>在服务器安装，从自己的电脑打开</strong></summary>

在电脑上转发两个访问端口（替换 SSH 主机）：

```bash
ssh -N -L 18443:127.0.0.1:18443 -L 18444:127.0.0.1:18444 user@your-server
```

将服务器上显示的 CA 证书复制到电脑并信任，再打开同样的两个 `localhost` 地址。默认所有服务仅监听主机本地地址。

为用户提供远程兑换时，在服务器上用现有域名代理服务，将兑换域名通过受信任 HTTPS 转发到 `https://localhost:18444`；上游校验使用本安装 CA，服务器名为 `localhost`。管理入口继续使用本机或 SSH 转发方式。网关、数据库与内部服务保持原监听配置。

</details>

<details>
<summary><strong>日常维护：查看状态、重启、更新与备份</strong></summary>

在源码目录执行：

```bash
python3 deploy/manage.py status
python3 deploy/manage.py logs
python3 deploy/manage.py stop
python3 deploy/manage.py start
```

忘记密码：`python3 deploy/manage.py reset-password`，旧登录会话会失效。

更新：先 `git pull --ff-only`，再运行 `python3 deploy/manage.py start --build`。工具会先构建、停下应用、备份，再迁移和启动；失败时保留资料，查看日志后继续同一安装。

备份：运行 `python3 deploy/manage.py backup`。这会暂停应用，在资料目录的 `backups/` 中保存数据库与配套加密资料、证书和配置。完成后运行 `start` 恢复服务。每次启动迁移前也会自动保存一份备份。

把完整备份复制到独立位置。恢复必须使用同一份备份中的 `database.dump` 与 `installation.tar.gz`；数据库与加密密钥必须配套，不能重新生成密钥代替。保留原资料目录与 Compose 项目标识，数据库持久卷在重启和更新时复用。

本机 CA 有效期 10 年，服务证书有效期 1 年；到期前用原 CA 续签叶证书，保持 keyring 不变，并重启服务。

</details>

<details>
<summary><strong>端口、自定义目录与启动异常</strong></summary>

首次安装可指定独立资料目录与连续六个端口的起点：

```bash
python3 deploy/manage.py start --data-dir /your/private/tsw-data --port-base 19440
```

此时管理端和兑换端分别为 `https://localhost:19443/owner/` 和 `https://localhost:19444/redeem/`。后续每条命令始终使用相同 `--data-dir`，端口会自动沿用。默认连续端口为 18440–18445。

| 遇到的问题 | 下一步 |
| --- | --- |
| 构建中断或依赖下载失败 | 确认网络可达后，再次运行同一个 `start` |
| 启动检查未通过 | 运行 `logs`，按实际报错检查端口、数据库或证书 |
| 浏览器提示证书错误 | 确认已在浏览器所在设备信任 CA，并使用 `localhost` 地址 |
| 登录或操作返回 403 | 使用启动输出的准确管理端地址，并重新登录 |
| 平台登录或探测失败 | 查看对应账号的结果；核对资料、权限与代理设置 |

应用后台默认最多使用 2 个 CPU 核心，可在启动前设置 `TSW_CONTROL_CPUS` 调整。代理池启动时只预热两个出口，空闲时停止定期浏览器验证；有任务时按任务并发准备连接，后台验证并发为 1。手动同步或验证代理仍按页面中的完整配置执行。

使用交流：**QQ 1129084117**。可复现的问题提交 [GitHub Issues](https://github.com/xft0202/Apophis-TeamSeatWatch/issues)，附已脱敏日志。

</details>
