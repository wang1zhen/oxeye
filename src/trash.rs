//! Moves a file to the system's trash, or leaves it where it is.
//!
//! Nothing here ever deletes a file for good: where there is no trash, for
//! example on a network share, the result is an error.

use std::path::Path;

/// Blocks until the file is gone, so call it from a worker thread.
pub fn trash(path: &Path) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    // Follows no link: a link itself is what goes to the trash.
    std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
    platform::trash(&path)?;
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("the system left the file where it is".to_owned()),
    }
}

/// The FreeDesktop.org trash specification 1.0.
#[cfg(target_os = "linux")]
mod platform {
    use std::{
        ffi::OsStr,
        fmt::Write as _,
        fs,
        io::{self, Write as _},
        os::unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt},
        },
        path::{Path, PathBuf},
    };

    pub fn trash(path: &Path) -> Result<(), String> {
        let home = dirs::data_dir().ok_or("there is no home folder")?;
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let user = unsafe { libc::geteuid() };
        trash_in(path, &home.join("Trash"), user).map_err(|error| error.to_string())
    }

    /// The volume a folder is on, wherever a link to it may be.
    fn device(folder: &Path) -> io::Result<u64> {
        fs::metadata(folder).map(|metadata| metadata.dev())
    }

    pub(super) fn trash_in(path: &Path, home: &Path, user: u32) -> io::Result<()> {
        // Links on the way are resolved, or the walk up to the top of the volume
        // would stop at them. The file itself may be a link and stays one.
        let folder = &path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let folder = &folder.canonicalize()?;
        let path = &folder.join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        let volume = device(folder)?;
        create_private(home)?;
        if device(home)? == volume {
            return move_into(home, path, path);
        }
        // Another volume has a trash of its own at its top folder.
        let top = folder
            .ancestors()
            .take_while(|folder| device(folder).is_ok_and(|other| other == volume))
            .last()
            .ok_or(io::ErrorKind::NotFound)?;
        let relative = path.strip_prefix(top).expect("an ancestor is a prefix");
        // An administrator may have set up a shared one; it must be safe to use.
        let shared = top.join(".Trash");
        let safe = fs::symlink_metadata(&shared)
            .is_ok_and(|found| found.is_dir() && found.mode() & 0o1000 != 0);
        if safe {
            let own = shared.join(user.to_string());
            if create_private(&own).is_ok() && move_into(&own, path, relative).is_ok() {
                return Ok(());
            }
        }
        let own = top.join(format!(".Trash-{user}"));
        create_private(&own)?;
        if !fs::symlink_metadata(&own)?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        move_into(&own, path, relative)
    }

    fn create_private(folder: &Path) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
    }

    fn move_into(trash: &Path, path: &Path, recorded: &Path) -> io::Result<()> {
        let (files, info) = (trash.join("files"), trash.join("info"));
        create_private(&files)?;
        create_private(&info)?;
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let (record, stored) = reserve(&info, &files, name)?;
        let result = record_origin(&record, recorded).and_then(|()| fs::rename(path, stored));
        if result.is_err() {
            let _ = fs::remove_file(record);
        }
        result
    }

    /// What Linux allows, less the ending of the info file. The record keeps the
    /// original name.
    const MAX_NAME: usize = 255 - ".trashinfo".len();

    /// At most `limit` bytes of a name, without half a character at the end.
    fn shortened(name: &OsStr, limit: usize) -> &OsStr {
        let bytes = name.as_bytes();
        let mut end = limit.min(bytes.len());
        while end > 0 && end < bytes.len() && bytes[end] & 0xC0 == 0x80 {
            end -= 1;
        }
        OsStr::from_bytes(&bytes[..end])
    }

    /// Creates the info file, which also claims the name in the trash.
    fn reserve(info: &Path, files: &Path, name: &OsStr) -> io::Result<(PathBuf, PathBuf)> {
        let whole = Path::new(name);
        for number in 1..10_000 {
            let mut free = name.to_owned();
            if number > 1 || name.len() > MAX_NAME {
                let mut end = std::ffi::OsString::new();
                if number > 1 {
                    end.push(format!(" {number}"));
                }
                if let Some(extension) = whole.extension() {
                    end.push(".");
                    end.push(extension);
                }
                let stem = whole.file_stem().unwrap_or(name);
                free = shortened(stem, MAX_NAME.saturating_sub(end.len())).to_owned();
                free.push(end);
            }
            let stored = files.join(&free);
            if fs::symlink_metadata(&stored).is_ok() {
                continue;
            }
            free.push(".trashinfo");
            let record = info.join(free);
            match fs::File::create_new(&record) {
                Ok(_) => return Ok((record, stored)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn record_origin(record: &Path, origin: &Path) -> io::Result<()> {
        let mut text = String::from("[Trash Info]\nPath=");
        for byte in origin.as_os_str().as_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                    text.push(char::from(*byte))
                }
                _ => write!(text, "%{byte:02X}").expect("a string takes everything"),
            }
        }
        writeln!(text, "\nDeletionDate={}", local_time()).expect("a string takes everything");
        let mut file = fs::OpenOptions::new().write(true).open(record)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    }

    fn local_time() -> String {
        // SAFETY: both pointers are valid for the calls, and `tm` is plain data
        // for which all zeros is a valid value.
        let now = unsafe {
            let seconds = libc::time(std::ptr::null_mut());
            let mut now: libc::tm = std::mem::zeroed();
            libc::localtime_r(&seconds, &mut now);
            now
        };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            now.tm_year + 1900,
            now.tm_mon + 1,
            now.tm_mday,
            now.tm_hour,
            now.tm_min,
            now.tm_sec
        )
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2_foundation::{NSFileManager, NSURL};
    use std::path::Path;

    pub fn trash(path: &Path) -> Result<(), String> {
        let url = NSURL::from_file_path(path).ok_or("the path is not valid")?;
        objc2::rc::autoreleasepool(|_| {
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, None)
                .map_err(|error| error.localizedDescription().to_string())
        })
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::path::Path;
    use windows::{
        Win32::{
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::Shell::{
                BHID_Transfer, FOLDERID_RecycleBinFolder, IShellItem, ITransferSource,
                KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderItem, TSF_NORMAL,
            },
        },
        core::HSTRING,
    };

    /// `ITransferSource::RecycleItem` rather than the usual `IFileOperation`:
    /// that one deletes for good whatever it cannot recycle, such as files on a
    /// network share. This one reports an error and leaves them alone.
    pub fn trash(path: &Path) -> Result<(), String> {
        // SAFETY: COM is initialized on this thread for as long as the
        // interfaces live, and every pointer passed is valid for its call.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|error| error.message())?;
            let result = recycle(path);
            CoUninitialize();
            result.map_err(|error| {
                if error.message().is_empty() {
                    // The copy engine's own codes have no text.
                    format!("the Recycle Bin refused it ({:#010x})", error.code().0)
                } else {
                    error.message()
                }
            })
        }
    }

    unsafe fn recycle(path: &Path) -> windows::core::Result<()> {
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            let bin: IShellItem =
                SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
            let source: ITransferSource = item.GetParent()?.BindToHandler(None, &BHID_Transfer)?;
            source.RecycleItem(&item, &bin, TSF_NORMAL.0 as u32)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real trash, so only CI machines run it.
    #[test]
    #[ignore = "puts a file into the real trash"]
    fn a_file_goes_to_the_real_trash() {
        let folder = tempfile::TempDir::new().unwrap();
        let path = folder.path().join("oxeye trash test ✓.png");
        std::fs::write(&path, b"picture").unwrap();
        trash(&path).unwrap();
        assert!(!path.exists());
        assert!(trash(&path).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_keeps_every_file_and_where_it_came_from() {
        let folder = tempfile::TempDir::new().unwrap();
        let bin = folder.path().join("data/Trash");
        let path = folder.path().join("猫 1.png");
        for content in [b"first", b"other"] {
            std::fs::write(&path, content).unwrap();
            platform::trash_in(&path, &bin, 1000).unwrap();
            assert!(!path.exists());
        }
        assert_eq!(std::fs::read(bin.join("files/猫 1.png")).unwrap(), b"first");
        assert_eq!(
            std::fs::read(bin.join("files/猫 1 2.png")).unwrap(),
            b"other"
        );
        let record = std::fs::read_to_string(bin.join("info/猫 1 2.png.trashinfo")).unwrap();
        let mut lines = record.lines();
        assert_eq!(lines.next(), Some("[Trash Info]"));
        let origin = lines.next().unwrap();
        assert!(origin.starts_with("Path=/") && origin.ends_with("/%E7%8C%AB%201.png"));
        let date = lines.next().unwrap().strip_prefix("DeletionDate=").unwrap();
        assert_eq!(date.len(), 19);

        assert!(platform::trash_in(&path, &bin, 1000).is_err());
        let left = std::fs::read_dir(bin.join("info")).unwrap().count();
        assert_eq!(left, 2, "a failure leaves no record");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_takes_long_names_and_follows_linked_folders_but_not_linked_files() {
        let folder = tempfile::TempDir::new().unwrap();
        let bin = folder.path().join("Trash");
        let real = folder.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let name = format!("{}.png", "猫".repeat(83));
        for _ in 0..2 {
            std::fs::write(real.join(&name), b"picture").unwrap();
            platform::trash_in(&real.join(&name), &bin, 1000).unwrap();
        }
        let kept = std::fs::read_dir(bin.join("files")).unwrap();
        let kept: Vec<_> = kept
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|name| name.ends_with(".png")));

        let linked = folder.path().join("linked");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        std::fs::write(real.join("a.png"), b"picture").unwrap();
        std::os::unix::fs::symlink(real.join("a.png"), real.join("b.png")).unwrap();
        platform::trash_in(&linked.join("b.png"), &bin, 1000).unwrap();
        assert!(real.join("a.png").exists() && !real.join("b.png").is_symlink());
        let record = std::fs::read_to_string(bin.join("info/b.png.trashinfo")).unwrap();
        assert!(record.contains("/real/b.png\n"), "{record}");
    }
}
