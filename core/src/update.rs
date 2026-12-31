//! Manual GitHub Releases update checker and SHA-256 verified Windows installer launcher.
//! Only runs on explicit user click; never polls in the background.
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

const REPO_API: &str = "https://api.github.com/repos/LazyKang/JLUConnect/releases/latest";
pub const RELEASES_URL: &str = "https://github.com/LazyKang/JLUConnect/releases";
const MAX_INSTALLER_BYTES: usize = 100 * 1024 * 1024;
const MAX_SHA_BYTES: usize = 4096;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub has_update: bool,
    pub notes: String,
    pub release_url: String,
    pub installer_name: String,
    #[serde(skip)]
    installer_url: String,
    #[serde(skip)]
    sha256_url: String,
    pub can_auto_install: bool,
    pub portable: bool,
    pub demo: bool,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_trusted_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

pub fn is_safe_installer_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.starts_with("JLUConnect-Setup-")
        && name.ends_with(".exe")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub fn parse_sha256_file(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_uppercase())
    } else {
        None
    }
}

pub fn is_portable_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.flag").is_file()))
        .unwrap_or(false)
}

fn summarize_notes(body: &str) -> String {
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with('#')
                && !l.starts_with('|')
                && !l.starts_with("---")
                && !l.starts_with('>')
        })
        .take(3)
        .collect();
    let joined = lines.join(" ");
    let mut out: String = joined.chars().take(160).collect();
    if joined.chars().count() > 160 {
        out.push('…');
    }
    out
}

fn build_client(timeout_secs: u64) -> Result<Client, String> {
    // Allow system proxy so campus users with Clash/proxy can reach GitHub Releases.
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(8))
        .user_agent(concat!("JLUConnect/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "无法初始化网络客户端".into())
}

fn parse_release(current: &str, release: GhRelease, portable: bool) -> Result<UpdateInfo, String> {
    let latest = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    if parse_semver(&latest).is_none() {
        return Err("远端发布版本号格式无效".into());
    }
    let has_update = is_newer(current, &latest);
    let mut installer_name = String::new();
    let mut installer_url = String::new();
    let mut sha256_url = String::new();
    let expected = format!("JLUConnect-Setup-{latest}-x64.exe");
    for asset in &release.assets {
        if asset.name == expected
            && is_safe_installer_name(&asset.name)
            && is_trusted_url(&asset.browser_download_url)
        {
            installer_name = asset.name.clone();
            installer_url = asset.browser_download_url.clone();
        }
    }
    if !installer_name.is_empty() {
        let wanted_sha = format!("{installer_name}.sha256");
        if let Some(sha_asset) = release.assets.iter().find(|a| {
            a.name.eq_ignore_ascii_case(&wanted_sha) && is_trusted_url(&a.browser_download_url)
        }) {
            sha256_url = sha_asset.browser_download_url.clone();
        }
    }
    let release_url = if is_trusted_url(&release.html_url) {
        release.html_url
    } else {
        RELEASES_URL.to_string()
    };
    let can_auto_install = cfg!(windows)
        && has_update
        && !portable
        && !installer_url.is_empty()
        && !sha256_url.is_empty();
    Ok(UpdateInfo {
        current: current.to_string(),
        latest,
        has_update,
        notes: summarize_notes(&release.body),
        release_url,
        installer_name,
        installer_url,
        sha256_url,
        can_auto_install,
        portable,
        demo: false,
    })
}

pub async fn check(demo: bool) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let portable = is_portable_install();
    if demo {
        return Ok(UpdateInfo {
            current,
            latest: "0.10.9".into(),
            has_update: true,
            notes: "演示模式模拟检测到新版本（不会发起真实网络请求或安装）".into(),
            release_url: RELEASES_URL.into(),
            installer_name: "JLUConnect-Setup-0.10.9-x64.exe".into(),
            installer_url: String::new(),
            sha256_url: String::new(),
            can_auto_install: false,
            portable,
            demo: true,
        });
    }
    let client = build_client(12)?;
    let resp = client
        .get(REPO_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "连接 GitHub 超时，请检查网络或代理设置后重试"
            } else {
                "无法连接 GitHub，请检查网络或代理设置后重试"
            }
        })?;
    let status = resp.status().as_u16();
    if status == 404 {
        return Err(
            "暂未读取到公开发布版本（若仓库当前为私有，需在 GitHub 设为公开后才可匿名检查）".into(),
        );
    }
    if status == 403 || status == 429 {
        return Err("GitHub 接口请求受限，请稍后再试".into());
    }
    if !resp.status().is_success() {
        return Err(format!("检查更新失败（HTTP {status}）"));
    }
    let body = resp.bytes().await.map_err(|_| "读取 GitHub 发布信息失败")?;
    let release: GhRelease =
        serde_json::from_slice(&body).map_err(|_| "解析 GitHub 发布信息失败")?;
    parse_release(&current, release, portable)
}

async fn download_and_verify_from(
    client: &Client,
    installer_url: &str,
    sha256_url: &str,
    dest_dir: &Path,
    installer_name: &str,
) -> Result<PathBuf, String> {
    if !is_safe_installer_name(installer_name) {
        return Err("安装包文件名不合法".into());
    }
    let sha_resp = client
        .get(sha256_url)
        .send()
        .await
        .map_err(|_| "下载 SHA-256 校验文件失败")?;
    if !sha_resp.status().is_success() {
        return Err("无法获取安装包 SHA-256 校验文件".into());
    }
    let sha_bytes = sha_resp
        .bytes()
        .await
        .map_err(|_| "读取 SHA-256 校验文件失败")?;
    if sha_bytes.len() > MAX_SHA_BYTES {
        return Err("校验文件大小异常".into());
    }
    let expected = parse_sha256_file(&String::from_utf8_lossy(&sha_bytes))
        .ok_or("SHA-256 校验文件格式无效")?;

    std::fs::create_dir_all(dest_dir).map_err(|_| "无法创建更新缓存目录")?;
    let part = dest_dir.join(format!("{installer_name}.part"));
    let final_path = dest_dir.join(installer_name);

    let mut resp = client
        .get(installer_url)
        .send()
        .await
        .map_err(|_| "下载安装包失败，请检查网络后重试")?;
    if !resp.status().is_success() {
        return Err(format!("下载安装包失败（HTTP {}）", resp.status().as_u16()));
    }
    // Drop the file handle before removing an interrupted download on Windows.
    struct PartialDownload<'a>(&'a Path);
    impl Drop for PartialDownload<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    let _cleanup = PartialDownload(&part);
    let mut file = std::fs::File::create(&part).map_err(|_| "无法创建临时安装包文件")?;
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    while let Some(chunk) = resp.chunk().await.map_err(|_| "下载安装包过程中连接中断")?
    {
        total = total.saturating_add(chunk.len());
        if total > MAX_INSTALLER_BYTES {
            return Err("安装包大小超出安全上限，已中止".into());
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|_| "写入安装包失败，请检查磁盘空间")?;
    }
    file.flush().map_err(|_| "刷新安装包缓存失败")?;
    drop(file);

    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    if actual != expected {
        return Err("安装包 SHA-256 校验未通过，已自动删除并取消安装".into());
    }
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&part, &final_path).map_err(|_| "保存安装包文件失败")?;
    Ok(final_path)
}

pub async fn download_and_launch(info: &UpdateInfo) -> Result<String, String> {
    if info.demo || !info.can_auto_install || !info.has_update {
        return Err("当前版本无法自动安装，请重新检查更新".into());
    }
    if !cfg!(windows) {
        return Err("一键覆盖安装目前仅支持 Windows 安装版，请前往发布页手动更新".into());
    }
    if is_portable_install() {
        return Err("当前为便携模式，请前往发布页下载新版压缩包覆盖".into());
    }
    if !is_trusted_url(&info.installer_url) || !is_trusted_url(&info.sha256_url) {
        return Err("下载地址不在 GitHub 官方信任域名内，已拒绝".into());
    }
    let dir = crate::store::data_dir()
        .ok()
        .map(|d| d.join("updates"))
        .unwrap_or_else(|| std::env::temp_dir().join("JLUConnect-Updates"));
    let client = build_client(180)?;
    let exe_path = download_and_verify_from(
        &client,
        &info.installer_url,
        &info.sha256_url,
        &dir,
        &info.installer_name,
    )
    .await?;

    #[cfg(windows)]
    {
        let current = std::env::current_exe().map_err(|_| "无法定位当前安装目录")?;
        let mut target = std::ffi::OsString::from("/DIR=");
        target.push(current.parent().ok_or("无法定位当前安装目录")?);
        std::process::Command::new(&exe_path)
            .args(["/SILENT", "/NORESTART", "/JLUUPDATE=1"])
            .arg(target)
            .spawn()
            .map_err(|_| "无法启动新版安装程序")?;
    }
    Ok(format!(
        "校验通过，正在启动 {} 自动覆盖升级…",
        info.installer_name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_and_url_safety_checks_work() {
        assert!(is_newer("0.10.1", "0.10.2"));
        assert!(is_newer("0.10.9", "0.11.0"));
        assert!(is_newer("0.10.1", "v1.0.0"));
        assert!(!is_newer("0.10.2", "0.10.2"));
        assert!(!is_newer("0.10.2", "0.10.1"));
        assert!(!is_newer("0.10.2", "not-a-ver"));

        assert!(is_trusted_url(
            "https://github.com/LazyKang/JLUConnect/releases/download/v0.10.1/JLUConnect-Setup-0.10.1-x64.exe"
        ));
        assert!(is_trusted_url(
            "https://objects.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(!is_trusted_url(
            "http://github.com/LazyKang/JLUConnect/releases"
        ));
        assert!(!is_trusted_url("https://evil.example.com/setup.exe"));

        assert!(is_safe_installer_name("JLUConnect-Setup-0.10.2-x64.exe"));
        assert!(!is_safe_installer_name(
            "../JLUConnect-Setup-0.10.2-x64.exe"
        ));
        assert!(!is_safe_installer_name("other.exe"));
    }

    fn release(tag: &str) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            html_url: String::new(),
            body: String::new(),
            assets: ["", ".sha256"]
                .into_iter()
                .map(|suffix| {
                    let name = format!("JLUConnect-Setup-0.10.9-x64.exe{suffix}");
                    GhAsset {
                        browser_download_url: format!("{RELEASES_URL}/download/v0.10.9/{name}"),
                        name,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn mismatched_release_and_portable_install_do_not_offer_auto_install() {
        let mismatch = parse_release("0.10.2", release("v0.10.10"), false).unwrap();
        assert!(!mismatch.can_auto_install);
        assert!(mismatch.installer_name.is_empty());
        let portable = parse_release("0.10.2", release("v0.10.9"), true).unwrap();
        assert!(portable.has_update && !portable.can_auto_install);
    }

    #[test]
    fn release_parser_extracts_installer_and_sha() {
        let info = parse_release("0.10.2", release("v0.10.9"), false).unwrap();
        assert!(serde_json::to_value(&info)
            .unwrap()
            .get("installerUrl")
            .is_none());
        assert!(info.has_update);
        assert_eq!(info.latest, "0.10.9");
        assert_eq!(info.installer_name, "JLUConnect-Setup-0.10.9-x64.exe");
        assert!(!info.sha256_url.is_empty());
        assert_eq!(info.can_auto_install, cfg!(windows));
    }

    #[tokio::test]
    async fn download_verifies_sha256_and_rejects_corrupted_file() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let payload = b"JLUConnect-test-installer-bytes";
        let good_sha: String = Sha256::digest(payload)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        let bad_sha = "0".repeat(64);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let good_line = format!("{good_sha}  JLUConnect-Setup-0.10.9-x64.exe");
        let bad_line = format!("{bad_sha}  JLUConnect-Setup-0.10.9-x64.exe");
        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body: &[u8] = if req.starts_with("GET /good.sha256") {
                    good_line.as_bytes()
                } else if req.starts_with("GET /bad.sha256") {
                    bad_line.as_bytes()
                } else {
                    payload
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len() + usize::from(req.starts_with("GET /interrupted.exe"))
                );
                let _ = s.write_all(resp.as_bytes()).await;
                let _ = s.write_all(body).await;
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let mut salt = [0u8; 8];
        getrandom::fill(&mut salt).unwrap();
        let dir = std::env::temp_dir().join(format!("JluUpd-{}", u64::from_le_bytes(salt)));
        let base = format!("http://{addr}");
        let ok_path = download_and_verify_from(
            &client,
            &format!("{base}/setup.exe"),
            &format!("{base}/good.sha256"),
            &dir,
            "JLUConnect-Setup-0.10.9-x64.exe",
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&ok_path).unwrap(), payload);

        let err = download_and_verify_from(
            &client,
            &format!("{base}/setup.exe"),
            &format!("{base}/bad.sha256"),
            &dir,
            "JLUConnect-Setup-0.10.9-x64.exe",
        )
        .await
        .unwrap_err();
        assert!(err.contains("SHA-256"));
        let interrupted = download_and_verify_from(
            &client,
            &format!("{base}/interrupted.exe"),
            &format!("{base}/good.sha256"),
            &dir,
            "JLUConnect-Setup-0.10.9-x64.exe",
        )
        .await;
        assert!(interrupted.is_err());
        assert!(!dir.join("JLUConnect-Setup-0.10.9-x64.exe.part").exists());
        assert_eq!(std::fs::read(&ok_path).unwrap(), payload);
        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
