//! How an assistant that starts its MCP servers itself (Claude Desktop, QuickAI's
//! llama-server) is to start `jsonquery-mcp`, the program that takes its calls to the
//! app. That depends on how JsonQuery was installed: the program beside the app, a
//! package manager's link to it on the `PATH`, the snap's command for it, the Microsoft
//! Store package's command for it, or the AppImage itself with `mcp` first (its AppRun
//! then starts the program inside).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What starts `jsonquery-mcp`: a program, and what it is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bridge {
    pub(super) command: PathBuf,
    pub(super) args: Vec<String>,
}

/// The program's name on this system.
pub(super) const FILE_NAME: &str = if cfg!(windows) {
    "jsonquery-mcp.exe"
} else {
    "jsonquery-mcp"
};

/// What starts `jsonquery-mcp` for the app that runs, if the program is beside it.
/// Looked for once: where the app was installed does not change while it runs.
pub(super) fn bridge() -> Option<&'static Bridge> {
    static FOUND: OnceLock<Option<Bridge>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            find(&exe, |name| std::env::var_os(name))
        })
        .as_ref()
}

/// [`bridge`], for the app's executable `exe` and the environment `var`.
fn find(exe: &Path, var: impl Fn(&str) -> Option<OsString>) -> Option<Bridge> {
    let program = exe.with_file_name(FILE_NAME);
    if !program.is_file() {
        return None;
    }
    let set = |name: &str| var(name).filter(|value| !value.is_empty());
    let runs_from = |name: &str| {
        set(name).is_some_and(|root| {
            exe.starts_with(&root)
                || std::fs::canonicalize(&root).is_ok_and(|root| exe.starts_with(root))
        })
    };
    // An AppImage runs from a mount that is gone once it ends: the AppImage stays.
    if runs_from("APPDIR") {
        if let Some(image) = set("APPIMAGE") {
            return Some(Bridge {
                command: image.into(),
                args: vec!["mcp".to_owned()],
            });
        }
    }
    // The snap's folder changes with each revision, and the program run from there
    // would not have the snap's home, where mcp.json is: the snap's command has both.
    if runs_from("SNAP") {
        if let Some(name) = set("SNAP_INSTANCE_NAME").or_else(|| set("SNAP_NAME")) {
            return Some(Bridge {
                command: format!("/snap/bin/{}.jsonquery-mcp", name.to_string_lossy()).into(),
                args: Vec::new(),
            });
        }
    }
    // The Microsoft Store's package is in a folder of WindowsApps named for its version,
    // which the next update replaces, and a program in it is started from outside by
    // the command the package gives it: an alias in the user's own WindowsApps, which
    // stays where it is.
    if exe
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("WindowsApps"))
    {
        if let Some(local) = set("LOCALAPPDATA") {
            let alias = Path::new(&local)
                .join("Microsoft")
                .join("WindowsApps")
                .join(FILE_NAME);
            // An alias is a reparse point that only starting a program follows: it is
            // looked at, not through.
            if std::fs::symlink_metadata(&alias).is_ok() {
                return Some(Bridge {
                    command: alias,
                    args: Vec::new(),
                });
            }
        }
    }
    let command = set("PATH")
        .and_then(|path| link_on(&path, &program))
        .unwrap_or(program);
    Some(Bridge {
        command,
        args: Vec::new(),
    })
}

/// Where the user's own copy of `jsonquery-mcp` is kept: beside `mcp.json`, in the app's
/// folder. The same path from one version to the next, so what Claude Desktop and QuickAI
/// were given goes on working when a newer copy takes its place.
pub(super) fn installed_path(folder: &Path) -> PathBuf {
    folder.join(FILE_NAME)
}

/// The copy of `jsonquery-mcp` the user installed (from [`download_url`], with
/// [`install`]) into `folder`, for a build that has none beside it, such as the
/// Microsoft Store's.
pub(super) fn downloaded(folder: &Path) -> Option<Bridge> {
    let command = installed_path(folder);
    command.is_file().then(|| Bridge {
        command,
        args: Vec::new(),
    })
}

/// The version `program` says it is (`jsonquery-mcp 0.6.0` gives `0.6.0`), or why it said
/// none. It is run, with no window of its own.
pub(super) fn version_of(program: &Path) -> Result<String, String> {
    let mut command = std::process::Command::new(program);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|e| format!("it does not run: {e}"))?;
    let said = String::from_utf8_lossy(&output.stdout);
    said.trim()
        .strip_prefix("jsonquery-mcp ")
        .filter(|version| !version.is_empty() && !version.contains(char::is_whitespace))
        .map(str::to_owned)
        .ok_or_else(|| "it is not jsonquery-mcp".to_owned())
}

/// `jsonquery-mcp` with `tag` before its extension, beside it in `folder`.
fn sibling(folder: &Path, tag: &str) -> PathBuf {
    folder.join(match FILE_NAME.strip_suffix(".exe") {
        Some(stem) => format!("{stem}.{tag}.exe"),
        None => format!("{FILE_NAME}.{tag}"),
    })
}

/// Puts the `jsonquery-mcp` of `picked` (the program, or a zip that holds it, as the
/// release's download does) at [`installed_path`] in `folder`, once it said it is
/// `jsonquery-mcp`; the version it said. The copy it replaces is moved aside first:
/// Windows lets a program that runs be renamed, not overwritten, so an assistant that
/// runs it keeps it until it starts again.
pub(super) fn install(picked: &Path, folder: &Path) -> Result<String, String> {
    let name = picked.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let bytes = if name.to_ascii_lowercase().ends_with(".zip") {
        zip_entry(picked, FILE_NAME)?
    } else {
        std::fs::read(picked).map_err(|e| format!("{name} could not be read: {e}"))?
    };
    std::fs::create_dir_all(folder).map_err(|e| format!("{} could not be made: {e}", folder.display()))?;
    let staged = sibling(folder, "new");
    std::fs::write(&staged, &bytes).map_err(|e| format!("{} could not be written: {e}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
    }
    let version = match version_of(&staged) {
        Ok(version) => version,
        Err(why) => {
            let _ = std::fs::remove_file(&staged);
            return Err(format!("{name}: {why}"));
        }
    };
    let target = installed_path(folder);
    let old = sibling(folder, "old");
    if target.exists() {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&target, &old).map_err(|e| {
            let _ = std::fs::remove_file(&staged);
            format!("the copy there could not be moved aside: {e}")
        })?;
    }
    std::fs::rename(&staged, &target).map_err(|e| format!("{} could not be put in place: {e}", target.display()))?;
    // Still running (an assistant has it), it stays until the next install.
    let _ = std::fs::remove_file(&old);
    Ok(version)
}

/// The file `wanted` (its name, in any folder of the zip) out of the zip at `path`,
/// stored or deflated, checked against its CRC.
fn zip_entry(path: &Path, wanted: &str) -> Result<Vec<u8>, String> {
    const LIMIT: u64 = 256 << 20;
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let bad = |why: &str| format!("{name} is not a zip that holds {wanted}: {why}");
    let data = std::fs::read(path).map_err(|e| format!("{name} could not be read: {e}"))?;
    let u16_at = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // The end of the central directory: its signature, at most a comment's length from the end.
    let floor = data.len().saturating_sub(22 + 0xFFFF);
    let end = (floor..=data.len().saturating_sub(22))
        .rev()
        .find(|&at| u32_at(at) == Some(0x0605_4b50))
        .ok_or_else(|| bad("no zip directory"))?;
    let entries = u16_at(end + 10).ok_or_else(|| bad("cut short"))?;
    let mut at = u32_at(end + 16).ok_or_else(|| bad("cut short"))? as usize;
    for _ in 0..entries {
        if u32_at(at) != Some(0x0201_4b50) {
            return Err(bad("a damaged directory"));
        }
        let field = |offset: usize| u16_at(at + offset).ok_or_else(|| bad("cut short"));
        let word = |offset: usize| u32_at(at + offset).ok_or_else(|| bad("cut short"));
        let (method, crc, packed, size) = (field(10)?, word(16)?, word(20)? as usize, word(24)? as u64);
        let (name_len, extra_len, comment_len) = (field(28)?, field(30)?, field(32)?);
        let local = word(42)? as usize;
        let entry = data.get(at + 46..at + 46 + name_len).ok_or_else(|| bad("cut short"))?;
        let entry = String::from_utf8_lossy(entry);
        at += 46 + name_len + extra_len + comment_len;
        let file = entry.rsplit(['/', '\\']).next().unwrap_or_default();
        if !file.eq_ignore_ascii_case(wanted) {
            continue;
        }
        if size > LIMIT {
            return Err(bad("it is too big"));
        }
        if u32_at(local) != Some(0x0403_4b50) {
            return Err(bad("a damaged entry"));
        }
        let skip = 30 + u16_at(local + 26).unwrap_or(0) + u16_at(local + 28).unwrap_or(0);
        let raw = data.get(local + skip..local + skip + packed).ok_or_else(|| bad("cut short"))?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                use std::io::Read;
                let mut out = Vec::with_capacity(size as usize);
                flate2::read::DeflateDecoder::new(raw)
                    .take(LIMIT)
                    .read_to_end(&mut out)
                    .map_err(|e| bad(&format!("it does not unpack: {e}")))?;
                out
            }
            _ => return Err(bad("it is packed in a way not read here")),
        };
        let mut check = flate2::Crc::new();
        check.update(&bytes);
        if bytes.len() as u64 != size || check.sum() != crc {
            return Err(bad("it is damaged (download it again)"));
        }
        return Ok(bytes);
    }
    Err(bad(&format!("no {wanted} in it")))
}

/// Where a build without `jsonquery-mcp` sends the user for it: the download of this
/// release that holds only the program (Windows), or the release's page.
pub(super) fn download_url() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let release = format!("{}/releases", super::super::REPO_URL);
    if cfg!(windows) {
        format!("{release}/download/v{version}/jsonquery-mcp-{version}-windows-x86_64.zip")
    } else {
        format!("{release}/tag/v{version}")
    }
}

/// The first `jsonquery-mcp` in the folders of `path` that is `program`, or a link to
/// it: what a package manager puts on the `PATH` (Homebrew's `bin`, winget's `Links`)
/// stays where it is when an upgrade puts the program in a folder of the new version.
fn link_on(path: &OsString, program: &Path) -> Option<PathBuf> {
    let real = program.canonicalize().ok()?;
    std::env::split_paths(path)
        .map(|folder| folder.join(FILE_NAME))
        .find(|candidate| candidate.canonicalize().is_ok_and(|c| c == real))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch_dir::ScratchDir;

    /// An install: `<dir>/<under>/jsonquery_gui`, with `jsonquery-mcp` beside it if
    /// `bridge`; the app's path.
    fn install(dir: &Path, under: &str, bridge: bool) -> PathBuf {
        let folder = dir.join(under);
        std::fs::create_dir_all(&folder).unwrap();
        if bridge {
            std::fs::write(folder.join(FILE_NAME), "").unwrap();
        }
        folder.join("jsonquery_gui")
    }

    fn env<'a>(pairs: &'a [(&'a str, OsString)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| {
            pairs
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        }
    }

    fn plain(command: PathBuf) -> Option<Bridge> {
        Some(Bridge {
            command,
            args: Vec::new(),
        })
    }

    #[test]
    fn the_program_beside_the_app_or_none_without_it() {
        let dir = ScratchDir::new("mcp-bridge", "beside");
        let exe = install(&dir, "a", true);
        assert_eq!(find(&exe, env(&[])), plain(exe.with_file_name(FILE_NAME)));
        let alone = install(&dir, "b", false);
        assert_eq!(find(&alone, env(&[])), None);
        // Neither the AppImage nor the snap gives one the app does not have.
        let image = [
            ("APPDIR", dir.join("b").into_os_string()),
            ("APPIMAGE", OsString::from("/home/u/jq.AppImage")),
        ];
        assert_eq!(find(&alone, env(&image)), None);
    }

    #[test]
    fn an_appimage_is_started_with_mcp_first() {
        let dir = ScratchDir::new("mcp-bridge", "appimage");
        let exe = install(&dir, "mount/usr/bin", true);
        let image = OsString::from("/home/u/Apps/jsonquery_gui-1.0.0-x86_64.AppImage");
        let vars = [
            ("APPDIR", dir.join("mount").into_os_string()),
            ("APPIMAGE", image.clone()),
        ];
        assert_eq!(
            find(&exe, env(&vars)),
            Some(Bridge {
                command: image.into(),
                args: vec!["mcp".to_owned()],
            })
        );
        // APPIMAGE handed down to an app that does not run from it (started from a
        // terminal that one opened) is not taken.
        let other = install(&dir, "elsewhere", true);
        assert_eq!(
            find(&other, env(&vars)),
            plain(other.with_file_name(FILE_NAME))
        );
    }

    #[test]
    fn a_snap_is_started_by_its_command() {
        let dir = ScratchDir::new("mcp-bridge", "snap");
        let exe = install(&dir, "snap/jsonquery-gui/12/bin", true);
        let snap = dir.join("snap/jsonquery-gui/12").into_os_string();
        let vars = [
            ("SNAP", snap.clone()),
            ("SNAP_NAME", OsString::from("jsonquery-gui")),
        ];
        assert_eq!(
            find(&exe, env(&vars)),
            plain("/snap/bin/jsonquery-gui.jsonquery-mcp".into())
        );
        // A second instance of the snap has a name of its own.
        let vars = [
            ("SNAP", snap),
            ("SNAP_NAME", OsString::from("jsonquery-gui")),
            ("SNAP_INSTANCE_NAME", OsString::from("jsonquery-gui_beta")),
        ];
        assert_eq!(
            find(&exe, env(&vars)),
            plain("/snap/bin/jsonquery-gui_beta.jsonquery-mcp".into())
        );
    }

    #[test]
    fn the_store_package_is_started_by_its_alias() {
        let dir = ScratchDir::new("mcp-bridge", "store");
        let exe = install(
            &dir,
            "Program Files/WindowsApps/Nujufas.jsonquerygui_1.0.0.0_x64__j01s9e7gq6y9p",
            true,
        );
        let local = dir.join("Local");
        let aliases = local.join("Microsoft").join("WindowsApps");
        let vars = [("LOCALAPPDATA", local.clone().into_os_string())];
        // Before the package has given the user its alias, the program beside the app.
        assert_eq!(find(&exe, env(&vars)), plain(exe.with_file_name(FILE_NAME)));
        std::fs::create_dir_all(&aliases).unwrap();
        std::fs::write(aliases.join(FILE_NAME), "").unwrap();
        assert_eq!(find(&exe, env(&vars)), plain(aliases.join(FILE_NAME)));
        // The app from a zip, on a computer that has the Store's package too, gives its
        // own program: the alias starts the package's.
        let unpacked = install(&dir, "Tools/jsonquery_gui-1.0.0-windows-x86_64", true);
        assert_eq!(
            find(&unpacked, env(&vars)),
            plain(unpacked.with_file_name(FILE_NAME))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_path_to_the_same_program_is_taken_over_its_versioned_folder() {
        let dir = ScratchDir::new("mcp-bridge", "path");
        let exe = install(&dir, "Cellar/jsonquery-gui/1.0.0/bin", true);
        let program = exe.with_file_name(FILE_NAME);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&program, bin.join(FILE_NAME)).unwrap();
        // Another jsonquery-mcp earlier on the PATH is another program: passed over.
        let other = install(&dir, "other", true).with_file_name(FILE_NAME);
        let path = std::env::join_paths([
            dir.join("nothing"),
            other.parent().unwrap().into(),
            bin.clone(),
        ])
        .unwrap();
        assert_eq!(
            find(&exe, env(&[("PATH", path)])),
            plain(bin.join(FILE_NAME))
        );
        let path = std::env::join_paths([other.parent().unwrap()]).unwrap();
        assert_eq!(find(&exe, env(&[("PATH", path)])), plain(program));
    }

    /// The program the user installed is found beside mcp.json, and only there (a copy
    /// left in a folder of its own is not taken for it).
    #[test]
    fn the_installed_bridge_is_found_beside_mcp_json() {
        let dir = ScratchDir::new("mcp-bridge", "downloaded");
        let folder = dir.join(".jsonquery");
        let unzipped = folder.join("jsonquery-mcp-1.0.0-windows-x86_64");
        std::fs::create_dir_all(&unzipped).unwrap();
        std::fs::write(unzipped.join(FILE_NAME), "").unwrap();
        assert_eq!(downloaded(&folder), None);
        std::fs::write(folder.join(FILE_NAME), "").unwrap();
        let found = downloaded(&folder).unwrap();
        assert_eq!(found.command, installed_path(&folder));
        assert!(found.args.is_empty());
        assert_eq!(downloaded(&dir.join("missing")), None);
    }

    /// A zip as the release's: the program out of it, whole; a damaged one, or one
    /// without it, is said to be so.
    #[test]
    fn the_program_comes_out_of_a_zip_checked() {
        use std::io::Write;
        let dir = ScratchDir::new("mcp-bridge", "zip");
        let program: Vec<u8> = (0..50_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let zip_path = dir.join("jsonquery-mcp-1.0.0-windows-x86_64.zip");
        // Python's zipfile is not at hand: a deflated entry and a stored one, written here.
        let mut zip = Vec::new();
        let mut central = Vec::new();
        let mut put = |zip: &mut Vec<u8>, name: &str, data: &[u8], deflate: bool| {
            let packed = if deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let mut crc = flate2::Crc::new();
            crc.update(data);
            let method: u16 = if deflate { 8 } else { 0 };
            let offset = zip.len() as u32;
            let le16 = |v: u16| v.to_le_bytes();
            let le32 = |v: u32| v.to_le_bytes();
            zip.extend(le32(0x0403_4b50));
            zip.extend(le16(20)); zip.extend(le16(0)); zip.extend(le16(method));
            zip.extend(le16(0)); zip.extend(le16(0));
            zip.extend(le32(crc.sum())); zip.extend(le32(packed.len() as u32)); zip.extend(le32(data.len() as u32));
            zip.extend(le16(name.len() as u16)); zip.extend(le16(0));
            zip.extend(name.as_bytes()); zip.extend(&packed);
            central.extend(le32(0x0201_4b50));
            central.extend(le16(20)); central.extend(le16(20)); central.extend(le16(0)); central.extend(le16(method));
            central.extend(le16(0)); central.extend(le16(0));
            central.extend(le32(crc.sum())); central.extend(le32(packed.len() as u32)); central.extend(le32(data.len() as u32));
            central.extend(le16(name.len() as u16)); central.extend(le16(0)); central.extend(le16(0));
            central.extend(le16(0)); central.extend(le16(0)); central.extend(le32(0)); central.extend(le32(offset));
            central.extend(name.as_bytes());
        };
        put(&mut zip, "README.md", b"read me", false);
        put(&mut zip, &format!("jsonquery-mcp-1.0.0-windows-x86_64/{FILE_NAME}"), &program, true);
        let at = zip.len() as u32;
        let size = central.len() as u32;
        zip.extend(&central);
        zip.extend(0x0605_4b50u32.to_le_bytes());
        zip.extend([0u8; 4]);
        zip.extend(2u16.to_le_bytes()); zip.extend(2u16.to_le_bytes());
        zip.extend(size.to_le_bytes()); zip.extend(at.to_le_bytes()); zip.extend(0u16.to_le_bytes());
        std::fs::write(&zip_path, &zip).unwrap();
        assert_eq!(zip_entry(&zip_path, FILE_NAME).unwrap(), program);
        assert!(zip_entry(&zip_path, "other.exe").unwrap_err().contains("no other.exe"));
        // a byte of the program changed: its CRC tells
        let mut damaged = zip.clone();
        let middle = damaged.len() / 2;
        damaged[middle] ^= 0x55;
        std::fs::write(&zip_path, &damaged).unwrap();
        assert!(zip_entry(&zip_path, FILE_NAME).is_err());
        std::fs::write(&zip_path, b"not a zip").unwrap();
        assert!(zip_entry(&zip_path, FILE_NAME).unwrap_err().contains("no zip directory"));
    }

    /// A zip the release's tooling made (Info-ZIP's zip), named by JQ_BRIDGE_ZIP: the
    /// Windows program comes out of it whole, as the one beside it (JQ_BRIDGE_EXE) is.
    /// Without them, nothing is checked.
    #[test]
    fn the_release_zip_reads() {
        let (Some(zip), Some(exe)) = (std::env::var_os("JQ_BRIDGE_ZIP"), std::env::var_os("JQ_BRIDGE_EXE")) else {
            return;
        };
        let bytes = zip_entry(Path::new(&zip), "jsonquery-mcp.exe").unwrap();
        assert!(bytes == std::fs::read(exe).unwrap(), "the program out of the zip differs");
    }

    /// Installing: what is not jsonquery-mcp is refused and leaves nothing; the program
    /// is put beside mcp.json, and a newer one takes the place of the one there.
    #[cfg(unix)]
    #[test]
    fn install_checks_the_program_and_replaces_the_copy_there() {
        let dir = ScratchDir::new("mcp-bridge", "install");
        let folder = dir.join(".jsonquery");
        let fake = |name: &str, says: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
            path
        };
        let wrong = fake("other", "something else 1.0");
        assert!(super::install(&wrong, &folder).unwrap_err().contains("not jsonquery-mcp"));
        assert!(!installed_path(&folder).exists());
        assert!(!sibling(&folder, "new").exists());
        let first = fake("first", "jsonquery-mcp 1.0.0");
        assert_eq!(super::install(&first, &folder).unwrap(), "1.0.0");
        assert_eq!(version_of(&installed_path(&folder)).unwrap(), "1.0.0");
        let second = fake("second", "jsonquery-mcp 1.1.0");
        assert_eq!(super::install(&second, &folder).unwrap(), "1.1.0");
        assert_eq!(version_of(&installed_path(&folder)).unwrap(), "1.1.0");
        assert!(!sibling(&folder, "old").exists());
        assert!(!sibling(&folder, "new").exists());
    }

    /// The download is this version's, on the project's releases.
    #[test]
    fn the_download_is_this_release_of_the_project() {
        let url = download_url();
        let version = env!("CARGO_PKG_VERSION");
        assert!(url.starts_with("https://github.com/nujufas/jsonquery_gui/releases/"), "{url}");
        assert!(url.contains(&format!("v{version}")), "{url}");
        if cfg!(windows) {
            assert!(url.ends_with(&format!("jsonquery-mcp-{version}-windows-x86_64.zip")), "{url}");
        }
    }
}
