//! The command line: `tiaotiaomao` (start the server), `--version`, `--help` and
//! `tiaotiaomao update [--check] [--yes] [--force]`. The old name `multihop` still works.

use std::io::{BufRead, Write};

use super::{UpdateError, Updater, CURRENT_VERSION};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateOptions {
    /// Only look, do not download
    pub check: bool,
    /// Do not ask
    pub yes: bool,
    /// Update even when the version is the same
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Serve,
    Version,
    Help,
    Update(UpdateOptions),
    /// `tiaotiaomao mcp`: the stdio MCP server that talks to `/api/v1`
    Mcp {
        url: String,
        token: String,
    },
    /// A message for the operator, then the exit code 2
    Invalid(String),
}

pub const HELP_TEXT: &str = "跳跳猫 TiaoTiaoMao（tiaotiaomao，旧名 multihop）

用法：
  tiaotiaomao                    启动服务（默认）
  tiaotiaomao update [选项]      从 GitHub Releases 检查并更新到最新版本
  tiaotiaomao mcp [选项]         启动 MCP 服务（stdio），让 AI 助手通过 /api/v1 管理网址
  tiaotiaomao --version          打印版本号（也可用 -V 或 version）
  tiaotiaomao --help             显示这份帮助（也可用 -h 或 help）

update 的选项：
  --check    只检查有没有新版本，不下载
  --yes      不询问，直接更新
  --force    版本相同时也强制更新

mcp 的选项：
  --url      后台地址，例如 http://127.0.0.1:3000（也可用环境变量 TIAOTIAOMAO_API_URL）
  --token    API 密钥，在后台「MCP 管理」页创建（也可用环境变量 TIAOTIAOMAO_API_TOKEN）

环境变量 TIAOTIAOMAO_UPDATE_DISABLE=1 可关闭内置更新。
旧的 MULTIHOP_ 前缀仍然可用，例如 MULTIHOP_UPDATE_DISABLE、MULTIHOP_API_TOKEN，用到时启动日志会提示改名。
服务启动时不会联网检查更新。只有运行 update、后台每天自动检查一次、或在后台点「检查更新」时才访问 GitHub。
";

/// The version line: `tiaotiaomao 1.2.0`
pub fn version_line() -> String {
    format!("tiaotiaomao {}", CURRENT_VERSION)
}

/// Read the arguments after the program name
pub fn parse_args(args: &[String]) -> Command {
    let Some(first) = args.first() else {
        return Command::Serve;
    };
    match first.as_str() {
        "--version" | "-V" | "version" => Command::Version,
        "--help" | "-h" | "help" => Command::Help,
        "update" => {
            let mut options = UpdateOptions::default();
            for arg in &args[1..] {
                match arg.as_str() {
                    "--check" => options.check = true,
                    "--yes" | "-y" => options.yes = true,
                    "--force" => options.force = true,
                    "--help" | "-h" => return Command::Help,
                    other => {
                        return Command::Invalid(format!(
                            "update 不认识的参数「{}」，可用：--check、--yes、--force",
                            other
                        ))
                    }
                }
            }
            Command::Update(options)
        }
        "mcp" => parse_mcp(&args[1..]),
        other => Command::Invalid(format!(
            "不认识的参数「{}」，运行 tiaotiaomao --help 查看用法",
            other
        )),
    }
}

/// `tiaotiaomao mcp --url <地址> --token <密钥>`. What the flags leave out is read from
/// `TIAOTIAOMAO_API_URL` and `TIAOTIAOMAO_API_TOKEN` (old names `MULTIHOP_API_URL` and
/// `MULTIHOP_API_TOKEN`). A message about a bad argument never repeats a value that was given,
/// so a key does not end up in a terminal log.
fn parse_mcp(args: &[String]) -> Command {
    let from_env = |name: &str| crate::env_compat::var(name);
    let mut url = from_env("TIAOTIAOMAO_API_URL");
    let mut token = from_env("TIAOTIAOMAO_API_TOKEN");
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg, None),
        };
        match flag {
            "--help" | "-h" => return Command::Help,
            "--url" | "--token" => {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        match args.get(i) {
                            Some(v) => v.clone(),
                            None => {
                                return Command::Invalid(format!("{} 后面要跟一个值", flag));
                            }
                        }
                    }
                };
                if flag == "--url" {
                    url = Some(value);
                } else {
                    token = Some(value);
                }
            }
            other if other.starts_with("--") => {
                return Command::Invalid(format!(
                    "mcp 不认识的参数「{}」，可用：--url、--token",
                    other
                ));
            }
            _ => {
                return Command::Invalid("mcp 有多余的参数，可用：--url、--token".to_string());
            }
        }
        i += 1;
    }
    match (url, token) {
        (Some(url), Some(token)) => Command::Mcp { url, token },
        (None, _) => Command::Invalid(
            "缺少后台地址：请用 --url 或环境变量 TIAOTIAOMAO_API_URL 提供，例如 http://127.0.0.1:3000"
                .to_string(),
        ),
        (_, None) => Command::Invalid(
            "缺少 API 密钥：请用 --token 或环境变量 TIAOTIAOMAO_API_TOKEN 提供".to_string(),
        ),
    }
}

/// Run `tiaotiaomao update` and return the exit code: 0 done (or nothing to do), 1 failed.
/// `ask` answers the question "update now?" (true to go on); `out` receives every message.
pub fn run_update_command(
    updater: &Updater,
    options: UpdateOptions,
    ask: &mut dyn FnMut() -> bool,
    out: &mut dyn Write,
) -> i32 {
    match run(updater, options, ask, out) {
        Ok(()) => 0,
        // no release yet is not a failure of the program
        Err(UpdateError::NoRelease) => {
            let _ = writeln!(out, "暂时没有可用版本：仓库还没有发布 Release。");
            0
        }
        Err(e) => {
            let _ = writeln!(out, "更新失败：{}", e);
            1
        }
    }
}

fn run(
    updater: &Updater,
    options: UpdateOptions,
    ask: &mut dyn FnMut() -> bool,
    out: &mut dyn Write,
) -> Result<(), UpdateError> {
    let report = updater.check()?;
    let latest = &report.release;
    let _ = writeln!(out, "当前版本：v{}", report.current);
    let _ = writeln!(out, "最新版本：v{}", latest.version_text);

    if !report.has_update && !options.force {
        let _ = writeln!(out, "已是最新版本 v{}，不需要更新。", report.current);
        return Ok(());
    }
    if report.has_update {
        let _ = writeln!(out, "发现新版本 v{}。", latest.version_text);
        if !latest.html_url.is_empty() {
            let _ = writeln!(out, "更新说明：{}", latest.html_url);
        }
    } else {
        let _ = writeln!(out, "版本相同，按 --force 重新安装一次。");
    }
    if options.check {
        if report.has_update {
            match updater.asset_problem(&report) {
                None => {
                    let _ = writeln!(out, "运行 tiaotiaomao update 即可更新。");
                }
                // e.g. Windows: the check works, the update does not
                Some(reason) => {
                    let _ = writeln!(out, "{}。", reason);
                }
            }
        }
        return Ok(());
    }
    // say early that this platform cannot update itself, before asking anything
    if let Some(reason) = updater.asset_problem(&report) {
        return Err(reason);
    }
    if !options.yes && !ask() {
        let _ = writeln!(out, "已取消，没有改动任何文件。");
        return Ok(());
    }

    let _ = writeln!(out, "正在下载并校验 v{} …", latest.version_text);
    let pending = updater.apply_release(latest)?;
    let _ = writeln!(out, "已更新到 v{}。", pending.version);
    if let Some(old) = &pending.installed.old {
        let _ = writeln!(
            out,
            "旧版本保留为 {}（下次更新时会先删除它）。",
            old.display()
        );
    }
    // this command is not the server: a running server keeps the old version until restarted
    let _ = writeln!(out, "请重启服务，新版本才会生效。");
    Ok(())
}

/// Ask on the terminal. Anything but `y` or `yes` (and a closed input) means no.
pub fn ask_on_terminal() -> bool {
    print!("是否现在更新？[y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}
