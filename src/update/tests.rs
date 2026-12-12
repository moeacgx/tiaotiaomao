//! Update tests. Every release is a local fake and every "installed program" is a file in a
//! temp directory: nothing goes online and the test binary itself is never replaced.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use super::cli::UpdateOptions;
use super::install::{extract_binary, install, swap_by_renaming_old, Strategy};
use super::testing::*;
use super::*;

/// A scratch directory holding a fake installed program, removed on drop
struct Sandbox {
    dir: PathBuf,
    exe: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let dir = std::env::temp_dir().join(format!(
            "tiaotiaomao-update-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(if cfg!(windows) {
            "tiaotiaomao.exe"
        } else {
            "tiaotiaomao"
        });
        fs::write(&exe, b"OLD PROGRAM").unwrap();
        Sandbox { dir, exe }
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn old(&self) -> PathBuf {
        let mut name = self.exe.as_os_str().to_owned();
        name.push(".old");
        PathBuf::from(name)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn this_asset() -> &'static str {
    ASSET_LINUX
}

fn updater_for(source: Arc<FakeSource>, sandbox: &Sandbox, asset: &'static str) -> Updater {
    let mut updater = Updater::for_test(source, &sandbox.exe, asset);
    updater.current = "1.0.0".to_string();
    updater
}

// ---- versions ----------------------------------------------------------------------------

#[test]
fn version_same_is_equal() {
    assert_eq!(v("1.0.0"), v("1.0.0"));
}

#[test]
fn version_remote_higher_is_newer() {
    assert!(v("1.0.1") > v("1.0.0"));
    assert!(v("1.1.0") > v("1.0.9"));
    assert!(v("2.0.0") > v("1.9.9"));
}

#[test]
fn version_remote_lower_is_not_newer() {
    assert!(v("0.9.9") < v("1.0.0"));
    assert!(v("1.0.0") <= v("1.0.1"));
}

#[test]
fn version_v_prefix_is_dropped() {
    assert_eq!(v("v1.2.3"), v("1.2.3"));
    assert_eq!(Version::parse("V2.0.0").unwrap(), v("2.0.0"));
}

#[test]
fn version_many_segments_compare_numerically() {
    assert!(v("1.2.10") > v("1.2.9"));
    assert!(v("1.0.0.1") > v("1.0.0"));
    assert_eq!(v("1.0"), v("1.0.0"));
    assert!(v("10.0.0") > v("9.99.99"));
}

#[test]
fn version_rejects_non_numbers() {
    assert!(Version::parse("").is_none());
    assert!(Version::parse("abc").is_none());
    assert!(Version::parse("1..2").is_none());
    assert!(Version::parse("1.x.2").is_none());
}

#[test]
fn version_suffix_is_ignored() {
    assert_eq!(v("1.0.0-rc1"), v("1.0.0"));
    assert_eq!(v("1.0.0+build5"), v("1.0.0"));
}

// ---- asset choice ------------------------------------------------------------------------

#[test]
fn asset_for_windows_is_a_manual_download() {
    // Windows has no published package: it can look for a new version but not replace itself
    let err = asset_name_for("windows", "x86_64", "msvc").unwrap_err();
    assert_eq!(err, UpdateError::WindowsManualOnly);
    assert_eq!(
        err.to_string(),
        "当前是 Windows，自动更新只支持 Linux，请手动下载替换"
    );
}

#[test]
fn asset_for_linux_x86_64() {
    assert_eq!(
        asset_name_for("linux", "x86_64", "gnu").unwrap(),
        "tiaotiaomao-linux-x86_64.tar.gz"
    );
}

#[test]
fn asset_for_unknown_platforms_is_an_error() {
    for (os, arch, env) in [
        ("macos", "aarch64", ""),
        ("linux", "aarch64", "gnu"),
        ("linux", "x86_64", "musl"),
        ("freebsd", "x86_64", ""),
    ] {
        let err = asset_name_for(os, arch, env).unwrap_err();
        assert_eq!(err, UpdateError::UnsupportedPlatform, "{os}/{arch}/{env}");
        assert_eq!(err.to_string(), "暂不支持在当前平台自动更新，请手动下载");
    }
}

#[test]
fn this_platform_maps_or_reports_unsupported() {
    match current_asset_name() {
        Ok(name) => assert_eq!(name, ASSET_LINUX),
        Err(e) => assert!(matches!(
            e,
            UpdateError::UnsupportedPlatform | UpdateError::WindowsManualOnly
        )),
    }
}

// ---- release JSON ------------------------------------------------------------------------

#[test]
fn release_json_is_read() {
    let release = FakeSource::new("v1.2.3").latest().unwrap();
    assert_eq!(release.version_text, "1.2.3");
    assert!(release.asset(ASSET_LINUX).is_some());
    assert!(release.asset(SUMS_NAME).is_some());
    assert!(release.notes.contains("新功能一"));
    assert!(release.html_url.ends_with("/v1.2.3"));
}

#[test]
fn bad_release_json_is_a_chinese_error() {
    assert!(matches!(
        Release::parse("not json"),
        Err(UpdateError::BadRelease(_))
    ));
    assert!(matches!(
        Release::parse(r#"{"tag_name":"nightly","assets":[]}"#),
        Err(UpdateError::BadRelease(_))
    ));
}

// ---- checksums ---------------------------------------------------------------------------

#[test]
fn sha256_matches() {
    let sums = sums_for(&[("a.zip", b"hello"), ("b.zip", b"world")]);
    assert!(verify_sha256(b"hello", &sums, "a.zip").is_ok());
    assert!(verify_sha256(b"world", &sums, "b.zip").is_ok());
    // the `*name` form of binary mode and upper-case hashes are accepted
    let star = format!("{}  *a.zip\n", sha256_hex(b"hello").to_uppercase());
    assert!(verify_sha256(b"hello", &star, "a.zip").is_ok());
}

#[test]
fn sha256_mismatch_and_missing_entry_are_refused() {
    let sums = sums_for(&[("a.zip", b"hello")]);
    assert!(matches!(
        verify_sha256(b"tampered", &sums, "a.zip"),
        Err(UpdateError::ChecksumMismatch(_))
    ));
    assert!(matches!(
        verify_sha256(b"hello", &sums, "other.zip"),
        Err(UpdateError::ChecksumMissing(_))
    ));
}

// ---- archives ----------------------------------------------------------------------------

#[test]
fn extract_tar_gz_takes_the_program_by_name() {
    let tgz = make_tar_gz("tiaotiaomao", FAKE_ELF);
    assert_eq!(extract_binary(ASSET_LINUX, &tgz).unwrap(), FAKE_ELF);
    // a folder in front of the name is fine: only the file name matters
    let nested = make_tar_gz("tiaotiaomao-1.0.1/tiaotiaomao", FAKE_ELF);
    assert_eq!(extract_binary(ASSET_LINUX, &nested).unwrap(), FAKE_ELF);
}

#[test]
fn extract_refuses_wrong_missing_or_broken_content() {
    let no_program = make_tar_gz("readme.txt", b"hi");
    assert!(matches!(
        extract_binary(ASSET_LINUX, &no_program),
        Err(UpdateError::Archive(_))
    ));
    let not_a_program = make_tar_gz("tiaotiaomao", b"just text");
    assert!(matches!(
        extract_binary(ASSET_LINUX, &not_a_program),
        Err(UpdateError::Archive(_))
    ));
    assert!(matches!(
        extract_binary(ASSET_LINUX, b"garbage"),
        Err(UpdateError::Archive(_))
    ));
    assert_eq!(
        extract_binary("tiaotiaomao-windows-x86_64.zip", b"x").unwrap_err(),
        UpdateError::UnsupportedPlatform
    );
}

// ---- swapping the program file -----------------------------------------------------------

#[test]
fn rename_old_strategy_keeps_old_and_installs_new() {
    let sb = Sandbox::new("rename-old");
    let done = install(&sb.exe, FAKE_ELF, Strategy::RenameOld).unwrap();
    assert_eq!(fs::read(&sb.exe).unwrap(), FAKE_ELF);
    assert_eq!(fs::read(sb.old()).unwrap(), b"OLD PROGRAM");
    assert_eq!(done.old.as_deref(), Some(sb.old().as_path()));
    assert_eq!(
        sb.files().len(),
        2,
        "no temp file is left: {:?}",
        sb.files()
    );
}

#[test]
fn atomic_rename_strategy_keeps_old_and_installs_new() {
    let sb = Sandbox::new("atomic");
    install(&sb.exe, FAKE_ELF, Strategy::AtomicRename).unwrap();
    assert_eq!(fs::read(&sb.exe).unwrap(), FAKE_ELF);
    assert_eq!(fs::read(sb.old()).unwrap(), b"OLD PROGRAM");
    assert_eq!(
        sb.files().len(),
        2,
        "no temp file is left: {:?}",
        sb.files()
    );
}

#[cfg(unix)]
#[test]
fn atomic_rename_makes_the_new_file_executable() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new("exec-bit");
    fs::set_permissions(&sb.exe, fs::Permissions::from_mode(0o644)).unwrap();
    install(&sb.exe, FAKE_ELF, Strategy::AtomicRename).unwrap();
    let mode = fs::metadata(&sb.exe).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111);
}

#[test]
fn the_next_update_removes_the_previous_old_file_first() {
    let sb = Sandbox::new("twice");
    install(&sb.exe, b"MZ first", Strategy::RenameOld).unwrap();
    install(&sb.exe, b"MZ second", Strategy::RenameOld).unwrap();
    assert_eq!(fs::read(&sb.exe).unwrap(), b"MZ second");
    // .old is the program replaced last, not the very first one
    assert_eq!(fs::read(sb.old()).unwrap(), b"MZ first");
}

#[test]
fn a_failed_second_rename_puts_the_old_program_back() {
    let sb = Sandbox::new("restore");
    let mut new = sb.exe.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new); // does not exist: the second rename must fail
    let result = swap_by_renaming_old(&sb.exe, &new, &sb.old());
    let message = result.err().unwrap().to_string();
    assert!(message.contains("已还原旧版本"), "{message}");
    assert_eq!(
        fs::read(&sb.exe).unwrap(),
        b"OLD PROGRAM",
        "the original program is back"
    );
    assert!(!sb.old().exists());
}

#[test]
fn rollback_puts_the_old_program_back() {
    let sb = Sandbox::new("rollback");
    let done = install(&sb.exe, FAKE_ELF, Strategy::RenameOld).unwrap();
    done.rollback().unwrap();
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

// ---- the whole flow with a fake release --------------------------------------------------

#[test]
fn update_to_newer_release_replaces_and_keeps_old() {
    let sb = Sandbox::new("flow-ok");
    let updater = updater_for(FakeSource::arc("v1.0.1"), &sb, this_asset());
    let pending = updater.update(false).unwrap();
    assert_eq!(pending.version, "1.0.1");
    assert_eq!(fs::read(&sb.exe).unwrap(), FAKE_ELF);
    assert_eq!(fs::read(sb.old()).unwrap(), b"OLD PROGRAM");
}

#[test]
fn checksum_mismatch_aborts_and_writes_nothing() {
    let sb = Sandbox::new("flow-bad-sum");
    let asset = this_asset();
    let mut source = FakeSource::new("v1.0.1");
    // the package changed after SHA256SUMS was made: the hash no longer matches
    let tampered = make_tar_gz("tiaotiaomao", b"ELF tampered");
    source.files.insert(asset.to_string(), tampered);
    let updater = updater_for(Arc::new(source), &sb, asset);
    let before = sb.files();
    let err = updater.update(false).err().unwrap();
    assert!(matches!(err, UpdateError::ChecksumMismatch(_)), "{err:?}");
    assert!(err.to_string().contains("没有改动任何文件"));
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    assert_eq!(sb.files(), before, "no .new or .old file was written");
}

#[test]
fn missing_checksum_file_aborts_and_writes_nothing() {
    let sb = Sandbox::new("flow-no-sums");
    let mut source = FakeSource::new("v1.0.1");
    source.files.remove(SUMS_NAME);
    let updater = updater_for(Arc::new(source), &sb, this_asset());
    let err = updater.update(false).err().unwrap();
    assert!(matches!(err, UpdateError::ChecksumMissing(_)), "{err:?}");
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    assert_eq!(sb.files().len(), 1);
}

#[test]
fn download_failure_changes_nothing() {
    let sb = Sandbox::new("flow-net");
    let mut source = FakeSource::new("v1.0.1");
    source.fail_download = Some(UpdateError::Network("下载失败：无法连接".into()));
    let updater = updater_for(Arc::new(source), &sb, this_asset());
    let err = updater.update(false).err().unwrap();
    assert!(matches!(err, UpdateError::Network(_)));
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    assert_eq!(sb.files().len(), 1);
}

#[test]
fn same_version_is_not_updated_unless_forced() {
    let sb = Sandbox::new("flow-same");
    let updater = updater_for(FakeSource::arc("v1.0.0"), &sb, this_asset());
    let err = updater.update(false).err().unwrap();
    assert!(matches!(err, UpdateError::AlreadyLatest(_)));
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    updater.update(true).unwrap();
    assert_ne!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

#[test]
fn lower_remote_version_is_not_installed() {
    let sb = Sandbox::new("flow-lower");
    let updater = updater_for(FakeSource::arc("v0.9.0"), &sb, this_asset());
    assert!(!updater.check().unwrap().has_update);
    assert!(matches!(
        updater.update(false),
        Err(UpdateError::AlreadyLatest(_))
    ));
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

#[test]
fn release_without_our_asset_is_refused() {
    let sb = Sandbox::new("flow-noasset");
    let asset = this_asset();
    let mut source = FakeSource::new("v1.0.1");
    // a release with neither package name is what "our asset is missing" means
    for name in asset_names() {
        source.files.remove(name);
    }
    debug_assert_eq!(source.files.len(), 1, "only SHA256SUMS is left");
    let updater = updater_for(Arc::new(source), &sb, asset);
    let report = updater.check().unwrap();
    assert!(report.has_update && !report.can_apply);
    assert!(matches!(
        updater.update(false),
        Err(UpdateError::AssetMissing(_))
    ));
}

#[test]
fn unsupported_platform_cannot_apply() {
    let sb = Sandbox::new("flow-platform");
    let mut updater = updater_for(FakeSource::arc("v1.0.1"), &sb, ASSET_LINUX);
    updater.asset = Err(UpdateError::UnsupportedPlatform);
    let report = updater.check().unwrap();
    assert!(report.has_update && !report.can_apply);
    let err = updater.update(false).err().unwrap();
    assert_eq!(err.to_string(), "暂不支持在当前平台自动更新，请手动下载");
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

#[test]
fn disabled_updater_refuses_everything_and_does_not_go_online() {
    let sb = Sandbox::new("flow-disabled");
    let source = FakeSource::arc("v1.0.1");
    let mut updater = updater_for(source.clone(), &sb, ASSET_LINUX);
    updater.enabled = false;
    assert_eq!(updater.check().err().unwrap(), UpdateError::Disabled);
    assert_eq!(updater.update(true).err().unwrap(), UpdateError::Disabled);
    assert!(source.downloads.lock().unwrap().is_empty());
}

#[test]
fn disable_switch_reads_one_and_true_only() {
    assert!(disabled_by(Some("1")));
    assert!(disabled_by(Some("true")));
    assert!(disabled_by(Some(" TRUE ")));
    assert!(!disabled_by(Some("0")));
    assert!(!disabled_by(Some("")));
    assert!(!disabled_by(None));
}

// ---- the command line --------------------------------------------------------------------

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn command_line_is_parsed() {
    assert_eq!(parse_args(&args(&[])), Command::Serve);
    for a in ["--version", "-V", "version"] {
        assert_eq!(parse_args(&args(&[a])), Command::Version);
    }
    for a in ["--help", "-h", "help"] {
        assert_eq!(parse_args(&args(&[a])), Command::Help);
    }
    assert_eq!(
        parse_args(&args(&["update"])),
        Command::Update(UpdateOptions::default())
    );
    assert_eq!(
        parse_args(&args(&["update", "--check", "--yes", "--force"])),
        Command::Update(UpdateOptions {
            check: true,
            yes: true,
            force: true
        })
    );
    assert!(matches!(
        parse_args(&args(&["update", "--bogus"])),
        Command::Invalid(_)
    ));
    assert!(matches!(parse_args(&args(&["serve"])), Command::Invalid(_)));
}

#[test]
fn version_line_uses_the_cargo_version() {
    assert_eq!(
        version_line(),
        format!("tiaotiaomao {}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(version_line(), "tiaotiaomao 1.4.0");
}

#[test]
fn help_text_is_chinese_and_lists_the_commands() {
    for word in [
        "update",
        "--version",
        "--help",
        "--check",
        "--yes",
        "--force",
        "MULTIHOP_UPDATE_DISABLE",
    ] {
        assert!(HELP_TEXT.contains(word), "{word}");
    }
    assert!(HELP_TEXT.contains("启动服务"));
}

fn run_cli(updater: &Updater, options: UpdateOptions, answer: bool) -> (i32, String) {
    let mut out = Vec::new();
    let code = run_update_command(updater, options, &mut || answer, &mut out);
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn cli_check_reports_without_downloading() {
    let sb = Sandbox::new("cli-check");
    let source = FakeSource::arc("v1.0.1");
    let updater = updater_for(source.clone(), &sb, this_asset());
    let options = UpdateOptions {
        check: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, options, true);
    assert_eq!(code, 0);
    assert!(
        text.contains("当前版本：v1.0.0") && text.contains("发现新版本 v1.0.1"),
        "{text}"
    );
    assert!(source.downloads.lock().unwrap().is_empty());
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

#[test]
fn cli_without_a_release_says_so_and_does_not_fail() {
    let sb = Sandbox::new("cli-norelease");
    let mut source = FakeSource::new("v1.0.1");
    source.fail_latest = Some(UpdateError::NoRelease);
    let updater = updater_for(Arc::new(source), &sb, ASSET_LINUX);
    let options = UpdateOptions {
        check: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, options, true);
    assert_eq!(code, 0);
    assert!(text.contains("暂时没有可用版本"), "{text}");
}

#[test]
fn cli_network_failure_is_a_chinese_message_and_exit_1() {
    let sb = Sandbox::new("cli-net");
    let mut source = FakeSource::new("v1.0.1");
    source.fail_latest = Some(UpdateError::Network(
        "检查更新：无法连接，请检查网络或稍后再试".into(),
    ));
    let updater = updater_for(Arc::new(source), &sb, ASSET_LINUX);
    let options = UpdateOptions {
        check: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, options, true);
    assert_eq!(code, 1);
    assert!(
        text.contains("更新失败") && text.contains("无法连接"),
        "{text}"
    );
}

#[test]
fn cli_asks_unless_yes_and_a_no_changes_nothing() {
    let sb = Sandbox::new("cli-ask");
    let updater = updater_for(FakeSource::arc("v1.0.1"), &sb, this_asset());
    let (code, text) = run_cli(&updater, UpdateOptions::default(), false);
    assert_eq!(code, 0);
    assert!(text.contains("已取消"), "{text}");
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    let yes = UpdateOptions {
        yes: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, yes, false);
    assert_eq!(code, 0);
    assert!(
        text.contains("已更新到 v1.0.1") && text.contains("请重启服务"),
        "{text}"
    );
    assert_ne!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
}

#[test]
fn cli_bad_checksum_exits_1_and_leaves_the_program_alone() {
    let sb = Sandbox::new("cli-badsum");
    let mut source = FakeSource::new("v1.0.1");
    source
        .files
        .insert(SUMS_NAME.to_string(), b"0000  nothing\n".to_vec());
    let updater = updater_for(Arc::new(source), &sb, this_asset());
    let yes = UpdateOptions {
        yes: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, yes, true);
    assert_eq!(code, 1);
    assert!(text.contains("更新失败"), "{text}");
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    assert_eq!(sb.files().len(), 1);
}

#[test]
fn cli_on_windows_checks_fine_but_says_to_download_by_hand() {
    let sb = Sandbox::new("cli-windows");
    let mut updater = updater_for(FakeSource::arc("v1.0.1"), &sb, ASSET_LINUX);
    updater.asset = Err(UpdateError::WindowsManualOnly);
    let check = UpdateOptions {
        check: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, check, true);
    assert_eq!(code, 0);
    assert!(
        text.contains("发现新版本 v1.0.1")
            && text.contains("当前是 Windows，自动更新只支持 Linux，请手动下载替换"),
        "{text}"
    );
    assert!(!text.contains("运行 tiaotiaomao update 即可更新"), "{text}");
    // an update attempt is refused before anything is asked or downloaded
    let yes = UpdateOptions {
        yes: true,
        ..Default::default()
    };
    let (code, text) = run_cli(&updater, yes, true);
    assert_eq!(code, 1);
    assert!(text.contains("当前是 Windows"), "{text}");
    assert_eq!(fs::read(&sb.exe).unwrap(), b"OLD PROGRAM");
    assert_eq!(sb.files().len(), 1);
}

// ---- 从 v1.0.0 平滑升级 ---------------------------------------------------------------
//
// v1.0.0 的更新器写死了四件事：releases/latest 的地址、包名 multihop-linux-x86_64.tar.gz、
// SHA256SUMS 里的同名条目、包里名为 multihop 的 ELF 文件。下面把 v1.0.0 的查找规则原样
// 复刻成一个测试夹具，对着新发布的资产清单跑一遍：旧程序必须能找到包、校验通过、解出程序。
// 规则出自 v1.0.0 的 src/update（mod.rs 的 ASSET_LINUX，install.rs 的 BIN_LINUX）。

/// v1.0.0 更新器眼里的一份发布：它只认这些名字
struct V100Updater<'a> {
    source: &'a FakeSource,
}

impl V100Updater<'_> {
    /// v1.0.0 的 `ASSET_LINUX`
    const ASSET: &'static str = "multihop-linux-x86_64.tar.gz";
    /// v1.0.0 的 `SUMS_NAME`
    const SUMS: &'static str = "SHA256SUMS";
    /// v1.0.0 的 `install::BIN_LINUX`
    const BIN: &'static str = "multihop";

    /// v1.0.0 的 `Updater::check`：按写死的包名在资产里找
    fn can_apply(&self) -> bool {
        self.source
            .latest()
            .map(|release| release.asset(Self::ASSET).is_some())
            .unwrap_or(false)
    }

    /// v1.0.0 的 `fetch_binary`：下载包和 SHA256SUMS，按包名校验，再按写死的文件名解包
    fn fetch_binary(&self) -> Result<Vec<u8>, UpdateError> {
        let release = self.source.latest()?;
        let asset = release
            .asset(Self::ASSET)
            .ok_or_else(|| UpdateError::AssetMissing(Self::ASSET.to_string()))?;
        let sums = release
            .asset(Self::SUMS)
            .ok_or_else(|| UpdateError::ChecksumMissing(Self::ASSET.to_string()))?;
        let archive = self.source.download(&asset.url)?;
        let sums_text = self.source.download(&sums.url)?;
        verify_sha256(&archive, &String::from_utf8_lossy(&sums_text), Self::ASSET)?;
        // v1.0.0 只看文件名叫 multihop 的条目，别的一概不认
        let got = extract_binary_compat_package(&archive, Self::BIN)?;
        Ok(got)
    }
}

/// v1.0.0 的 `extract_tar_gz` + ELF 检查，原样搬过来，只认一个文件名
fn extract_binary_compat_package(archive: &[u8], want: &str) -> Result<Vec<u8>, UpdateError> {
    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(archive));
    let mut tar = tar::Archive::new(decoder);
    for entry in tar
        .entries()
        .map_err(|_| UpdateError::Archive("安装包无法解压".to_string()))?
    {
        let entry = entry.map_err(|_| UpdateError::Archive("安装包无法解压".to_string()))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let is_wanted = entry
            .path()
            .map_err(|_| UpdateError::Archive("安装包无法解压".to_string()))?
            .file_name()
            .is_some_and(|n| n == want);
        if is_wanted {
            let mut out = Vec::new();
            use std::io::Read;
            entry
                .take(1024 * 1024 * 1024)
                .read_to_end(&mut out)
                .map_err(|_| UpdateError::Archive("安装包无法解压".to_string()))?;
            if !out.starts_with(b"ELF") {
                return Err(UpdateError::Archive("不是 Linux 程序".to_string()));
            }
            return Ok(out);
        }
    }
    Err(UpdateError::Archive(format!("没有找到 {}", want)))
}

#[test]
fn v1_0_0_can_find_verify_and_unpack_the_new_release() {
    // 每次发布同时产出两个包，旧的就在这里
    let source = FakeSource::new("v1.0.1");
    let old = V100Updater { source: &source };
    assert!(
        old.can_apply(),
        "v1.0.0 找不到 {}，它就无法升级",
        V100Updater::ASSET
    );
    let bytes = old.fetch_binary().expect("v1.0.0 解不出程序");
    assert_eq!(bytes, FAKE_ELF);
    // 校验和也认旧包名
    let sums = String::from_utf8(
        source
            .files
            .get(V100Updater::SUMS)
            .expect("没有 SHA256SUMS")
            .clone(),
    )
    .unwrap();
    assert!(expected_sha256(&sums, V100Updater::ASSET).is_some());
    assert!(expected_sha256(&sums, ASSET_LINUX).is_some());
}

#[test]
fn v1_0_0_is_told_apart_by_an_old_style_release() {
    // 只有新包名字的发布，v1.0.0 确实找不到——这正是必须两个包都发的原因
    let mut source = FakeSource::with_files("v1.0.1", &[]);
    source.publish_package(ASSET_LINUX, "tiaotiaomao");
    let old = V100Updater { source: &source };
    assert!(!old.can_apply());
    assert!(matches!(
        old.fetch_binary(),
        Err(UpdateError::AssetMissing(_))
    ));
}

#[test]
fn the_new_updater_prefers_the_new_name_and_still_takes_the_old_one() {
    let sb = Sandbox::new("both-names");
    let source = Arc::new(FakeSource::new("v1.0.1"));

    // 两个包都在：下载新名字的那个
    let report = updater_for(source.clone(), &sb, ASSET_LINUX)
        .check()
        .unwrap();
    assert!(report.can_apply);
    let pending = updater_for(source.clone(), &sb, ASSET_LINUX)
        .apply_release(&report.release)
        .unwrap();
    assert_eq!(pending.version, "1.0.1");
    assert_eq!(fs::read(&sb.exe).unwrap(), FAKE_ELF);
    let downloaded = source.downloads.lock().unwrap().clone();
    assert!(
        downloaded.contains(&ASSET_LINUX.to_string()),
        "{downloaded:?}"
    );

    // 只有旧包名字的发布（发版过渡期可能出现）：新版更新器也能用
    let mut legacy_only = FakeSource::with_files("v1.0.2", &[]);
    legacy_only.publish_package(ASSET_LINUX_LEGACY, "multihop");
    let legacy_only = Arc::new(legacy_only);
    let report = updater_for(legacy_only.clone(), &sb, ASSET_LINUX)
        .check()
        .unwrap();
    assert!(report.can_apply);
    let binary = updater_for(legacy_only, &sb, ASSET_LINUX)
        .fetch_binary(&report.release)
        .unwrap();
    assert_eq!(binary, FAKE_ELF);
}

#[test]
fn both_package_names_and_both_program_names_are_accepted() {
    let new_pkg = make_tar_gz("tiaotiaomao", FAKE_ELF);
    let old_pkg = make_tar_gz("multihop", FAKE_ELF);
    for asset in [ASSET_LINUX, ASSET_LINUX_LEGACY] {
        assert_eq!(extract_binary(asset, &new_pkg).unwrap(), FAKE_ELF);
        assert_eq!(extract_binary(asset, &old_pkg).unwrap(), FAKE_ELF);
    }
    assert_eq!(
        asset_names(),
        [ASSET_LINUX, ASSET_LINUX_LEGACY],
        "新名字排在前面"
    );
}

#[test]
fn the_latest_url_points_at_the_new_repository() {
    assert_eq!(
        LATEST_URL,
        "https://api.github.com/repos/moeacgx/tiaotiaomao/releases/latest"
    );
}
