use crate::{
    git::{self, Remote},
    i18n::Message,
};
use serde::Serialize;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
use tokio::sync::watch;

const ACCESS: &str = "error.repo_path_access";
const INVALID: &str = "error.repo_path_invalid";
const UNSAFE: &str = "error.repo_path_unsafe";
const OWNER_FILE: &str = "repowarden-owner";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PathCheck {
    Missing,
    Empty,
    MatchingRepo,
    OtherRepo,
    NonEmptyNoGit,
}

fn reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn safe_component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.eq_ignore_ascii_case(".git")
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|ch| ch.is_control() || "<>:\"|?*".contains(ch))
        && !["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                [
                    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³",
                ]
                .contains(&n)
            })
        })
}

pub fn clone_destination(parent: &Path, remote: &Remote<'_>) -> Result<PathBuf, Message> {
    if !parent.is_absolute() || !safe_component(remote.repo) {
        return Err(INVALID.into());
    }
    Ok(parent.join(remote.repo))
}

pub fn normalize(path: &Path) -> Result<PathBuf, Message> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(INVALID.into());
    }
    let mut cursor = PathBuf::new();
    let mut missing = false;
    for component in path.components() {
        match component {
            #[cfg(windows)]
            Component::Prefix(p)
                if !matches!(
                    p.kind(),
                    std::path::Prefix::Disk(_) | std::path::Prefix::UNC(_, _)
                ) =>
            {
                return Err(INVALID.into())
            }
            Component::Prefix(_) => {
                cursor.push(component);
                continue;
            }
            Component::RootDir => {}
            Component::Normal(name) if name.to_str().is_some_and(safe_component) => {}
            _ => return Err(INVALID.into()),
        }
        cursor.push(component);
        if missing {
            continue;
        }
        match fs::symlink_metadata(&cursor) {
            Ok(metadata) if reparse(&metadata) => return Err(UNSAFE.into()),
            Ok(metadata) if !metadata.is_dir() => return Err(INVALID.into()),
            Ok(_) => cursor = dunce::canonicalize(&cursor).map_err(|_| ACCESS)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing = true,
            Err(_) => return Err(ACCESS.into()),
        }
    }
    Ok(cursor)
}

fn key(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| {
            let component = component.as_os_str().to_string_lossy();
            if cfg!(windows) {
                component.to_lowercase()
            } else {
                component.into_owned()
            }
        })
        .collect()
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

pub fn within(path: &Path, base: &Path) -> bool {
    key(path).starts_with(&key(base))
}

pub fn overlaps(a: &Path, b: &Path) -> bool {
    within(a, b) || within(b, a)
}

pub fn check_git_entry(path: &Path) -> Result<(), Message> {
    match fs::symlink_metadata(path.join(".git")) {
        Ok(metadata) if reparse(&metadata) => Err(UNSAFE.into()),
        Ok(metadata) if metadata.is_dir() || metadata.is_file() => Ok(()),
        Ok(_) => Err("error.sync_checkout".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err("error.sync_checkout".into()),
        Err(_) => Err(ACCESS.into()),
    }
}

pub async fn inspect(
    path: &Path,
    remote: &Remote<'_>,
    cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<PathCheck, Message> {
    let mut entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(PathCheck::Missing),
        Err(_) => return Err(ACCESS.into()),
    };
    if entries.next().transpose().map_err(|_| ACCESS)?.is_none() {
        return Ok(PathCheck::Empty);
    }
    match fs::symlink_metadata(path.join(".git")) {
        Ok(metadata) if reparse(&metadata) => Err(UNSAFE.into()),
        Ok(metadata) if metadata.is_dir() || metadata.is_file() => {
            match git::matches_origin(path, remote, cancel).await {
                Ok(true) => Ok(PathCheck::MatchingRepo),
                Ok(false) => Ok(PathCheck::OtherRepo),
                Err(error) if ["error.git_not_found", "error.git_failed"].contains(&error.code) => {
                    Ok(PathCheck::OtherRepo)
                }
                Err(error) => Err(error),
            }
        }
        Ok(_) => Ok(PathCheck::OtherRepo),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(PathCheck::NonEmptyNoGit),
        Err(_) => Err(ACCESS.into()),
    }
}

pub fn staging_dir(path: &Path) -> Result<tempfile::TempDir, Message> {
    let parent = path
        .ancestors()
        .skip(1)
        .find(|path| path.is_dir())
        .ok_or(ACCESS)?;
    tempfile::Builder::new()
        .prefix(".repowarden-")
        .tempdir_in(parent)
        .map_err(|_| ACCESS.into())
}

fn marker(id: &str, target: &Path, directory: &Path) -> io::Result<String> {
    #[cfg(windows)]
    let identity = {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let handle = fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(directory)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        format!(
            "{:08x}:{:08x}{:08x}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        )
    };
    #[cfg(not(windows))]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(directory)?;
        format!("{}:{}", metadata.dev(), metadata.ino())
    };
    Ok(format!("{id}\n{}\n{identity}\n", key(target).join("/")))
}

pub fn publish(staged: &Path, original: &Path, id: &str) -> Result<(), Message> {
    let path = normalize(original)?;
    if !same_path(original, &path) {
        return Err(UNSAFE.into());
    }
    let owner = marker(id, &path, staged).map_err(|_| ACCESS)?;
    fs::write(staged.join(".git").join(OWNER_FILE), owner).map_err(|_| ACCESS)?;
    fs::create_dir_all(path.parent().ok_or(INVALID)?).map_err(|_| ACCESS)?;
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() && !reparse(&metadata) => {
            // Only remove an empty directory. Never replace existing contents.
            fs::remove_dir(&path).map_err(|_| "error.repo_path_occupied")?;
        }
        Ok(_) => return Err("error.repo_path_occupied".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(ACCESS.into()),
    }
    move_dir(staged, &path).map_err(|_| ACCESS.into())
}

#[cfg(windows)]
pub fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    // MoveFileW never replaces a destination created between validation and rename.
    let result = unsafe { MoveFileW(wide(from).as_ptr(), wide(to).as_ptr()) };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

pub fn verify_marker(directory: &Path, target: &Path, id: &str) -> Result<(), Message> {
    let metadata = fs::symlink_metadata(directory).map_err(|_| UNSAFE)?;
    if reparse(&metadata) || !metadata.is_dir() {
        return Err(UNSAFE.into());
    }
    let git = directory.join(".git");
    let git_metadata = fs::symlink_metadata(&git).map_err(|_| UNSAFE)?;
    if reparse(&git_metadata) || !git_metadata.is_dir() {
        return Err(UNSAFE.into());
    }
    let marker_path = git.join(OWNER_FILE);
    let metadata = fs::symlink_metadata(&marker_path).map_err(|_| UNSAFE)?;
    if reparse(&metadata)
        || !metadata.is_file()
        || metadata.len() > 16 * 1024
        || fs::read_to_string(marker_path).map_err(|_| UNSAFE)?
            != marker(id, target, directory).map_err(|_| UNSAFE)?
    {
        return Err(UNSAFE.into());
    }
    Ok(())
}

#[cfg(windows)]
fn clear_readonly(file: &fs::File) -> io::Result<()> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    let handle = file.as_raw_handle();
    // Work on the open entry; never clear read-only on a linked external file.
    unsafe {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if GetFileInformationByHandle(handle, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.nNumberOfLinks != 1 || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("Read-only linked file"));
        }
        let mut attributes = info.dwFileAttributes & !FILE_ATTRIBUTE_READONLY;
        if attributes == 0 {
            attributes = FILE_ATTRIBUTE_NORMAL;
        }
        let basic = FILE_BASIC_INFO {
            FileAttributes: attributes,
            ..Default::default()
        };
        if SetFileInformationByHandle(
            handle,
            FileBasicInfo,
            (&basic as *const FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn open_pinned(path: &Path, access: u32) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::*;
    // Block renames and reparse-point changes while using paths below this handle.
    fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | access)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(windows)]
fn pin_directory(path: &Path, access: u32) -> io::Result<fs::File> {
    use windows_sys::Win32::Storage::FileSystem::FILE_LIST_DIRECTORY;
    // Attribute-only access does not enforce Windows file sharing restrictions.
    let file = open_pinned(path, access | FILE_LIST_DIRECTORY)?;
    let metadata = file.metadata()?;
    if reparse(&metadata) || !metadata.is_dir() {
        return Err(io::Error::other("Unsafe directory"));
    }
    Ok(file)
}

#[cfg(windows)]
fn delete_by_handle(file: fs::File) -> io::Result<()> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    // There is no pathname-based fallback if this filesystem refuses handle deletion.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfoEx,
            (&disposition as *const FILE_DISPOSITION_INFO_EX).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn erase_children(dir: &Path, in_git: bool, skip: Option<&str>) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_WRITE_ATTRIBUTES};
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        if skip.is_some_and(|name_to_skip| name.eq_ignore_ascii_case(name_to_skip)) {
            continue;
        }
        if !name.to_str().is_some_and(safe_component) {
            return Err(io::Error::other("Unsafe directory entry name"));
        }
        let path = item.path();
        let file = open_pinned(
            &path,
            DELETE | if in_git { FILE_WRITE_ATTRIBUTES } else { 0 },
        )?;
        let metadata = file.metadata()?;
        if !reparse(&metadata) {
            if metadata.is_dir() {
                erase_children(&path, in_git, None)?;
            } else if in_git && metadata.is_file() && metadata.permissions().readonly() {
                clear_readonly(&file)?;
            }
        }
        delete_by_handle(file)?;
    }
    Ok(())
}

#[cfg(windows)]
pub fn erase_detached(path: &Path, target: &Path, id: &str) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    let ancestors: Vec<_> = path.ancestors().skip(1).collect();
    let _parents = ancestors
        .into_iter()
        .rev()
        .map(|path| pin_directory(path, 0))
        .collect::<io::Result<Vec<_>>>()?;
    let checkout = pin_directory(path, DELETE)?;
    let git = path.join(".git");
    let git_dir = pin_directory(&git, DELETE)?;
    verify_marker(path, target, id).map_err(|_| io::Error::other("Clone identity changed"))?;
    erase_children(path, false, Some(".git"))?;
    erase_children(&git, true, None)?;
    delete_by_handle(git_dir)?;
    delete_by_handle(checkout)
}

#[cfg(not(windows))]
pub fn erase_detached(_path: &Path, _target: &Path, _id: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Handle-based deletion is unavailable",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn validates_local_repos_without_changing_origin() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = normalize(&root.path().join("repo")).unwrap();
        let remote = Remote::parse("xcl-dev/xcl").unwrap();
        let check = || tauri::async_runtime::block_on(inspect(&path, &remote, None)).unwrap();
        assert_eq!(check(), PathCheck::Missing);
        fs::create_dir(&path).unwrap();
        assert_eq!(check(), PathCheck::Empty);
        let file = path.join("owner-file");
        fs::write(&file, b"unchanged").unwrap();
        assert_eq!(check(), PathCheck::NonEmptyNoGit);

        let git = crate::auth::executable("git").unwrap();
        let command = |args: &[&str]| {
            assert!(Command::new(&git)
                .arg("-C")
                .arg(&path)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        command(&["init", "--template="]);
        command(&["remote", "add", "origin", "git@github.com:XCL-DEV/XCL.git"]);
        assert_eq!(check(), PathCheck::MatchingRepo);
        command(&[
            "remote",
            "set-url",
            "origin",
            "https://github.com/Marvisak/VIctory.git",
        ]);
        assert_eq!(check(), PathCheck::OtherRepo);
        assert_eq!(fs::read(&file).unwrap(), b"unchanged");
    }

    #[test]
    fn published_clone_uses_directory_identity_and_does_not_overwrite_files() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = normalize(&root.path().join("repo")).unwrap();
        let stage = staging_dir(&path).unwrap();
        let work = stage.path().join("clone");
        fs::create_dir_all(work.join(".git")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep"), b"data").unwrap();
        assert_eq!(
            publish(&work, &path, "id").unwrap_err().code,
            "error.repo_path_occupied"
        );
        assert_eq!(fs::read(path.join("keep")).unwrap(), b"data");
        fs::remove_file(path.join("keep")).unwrap();
        publish(&work, &path, "id").unwrap();
        assert!(verify_marker(&path, &path, "id").is_ok());
        assert!(verify_marker(&path, &path, "different-id").is_err());
        move_dir(&path, &work).unwrap();
        assert!(verify_marker(&work, &path, "id").is_ok());
        fs::create_dir_all(path.join(".git")).unwrap();
        fs::copy(
            work.join(".git").join(OWNER_FILE),
            path.join(".git").join(OWNER_FILE),
        )
        .unwrap();
        assert!(verify_marker(&path, &path, "id").is_err());
        #[cfg(windows)]
        {
            let file = work.join(".git").join("readonly-pack");
            fs::write(&file, b"test file").unwrap();
            let mut permissions = fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(true);
            fs::set_permissions(file, permissions).unwrap();
            fs::create_dir_all(work.join("source/nested")).unwrap();
            fs::write(work.join("source/nested/data"), b"file").unwrap();
            erase_detached(&work, &path, "id").unwrap();
            assert!(!work.exists());
        }
        assert!(path.join(".git").join(OWNER_FILE).is_file());
    }

    #[cfg(windows)]
    #[test]
    fn deletion_never_changes_readonly_attributes_of_hardlinked_files() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = normalize(&root.path().join("repo")).unwrap();
        let stage = staging_dir(&path).unwrap();
        let work = stage.path().join("clone");
        fs::create_dir_all(work.join(".git")).unwrap();
        publish(&work, &path, "id").unwrap();
        let outside = root.path().join("keep");
        fs::write(&outside, b"keep me").unwrap();
        let linked = path.join(".git").join("pack");
        fs::hard_link(&outside, &linked).unwrap();
        let original_permissions = fs::metadata(&outside).unwrap().permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&outside, permissions.clone()).unwrap();
        fs::set_permissions(&linked, permissions).unwrap();
        move_dir(&path, &work).unwrap();
        let result = erase_detached(&work, &path, "id");
        let readonly = fs::metadata(&outside).unwrap().permissions().readonly();
        fs::set_permissions(&outside, original_permissions).unwrap();
        assert!(result.is_err());
        assert!(readonly);
        assert_eq!(fs::read(&outside).unwrap(), b"keep me");
        assert!(work.join(".git/pack").exists());
    }

    #[test]
    fn clone_destination_uses_parsed_repo_name_without_touching_disk() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let base = root.path().join("clones");
        for url in ["owner/Project", "https://github.com/owner/Project.git"] {
            let result = clone_destination(&base, &Remote::parse(url).unwrap()).unwrap();
            assert_eq!(result, base.join("Project"));
        }
        assert!(!base.exists());
        assert!(clone_destination(&base, &Remote::parse("owner/NUL").unwrap()).is_err());
        assert!(clone_destination(
            Path::new("relative"),
            &Remote::parse("owner/Project").unwrap()
        )
        .is_err());
    }

    #[test]
    fn rejects_reserved_paths_and_path_traversal() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for path in [
            PathBuf::from("relative"),
            root.join("../repo"),
            root.join("NUL.txt"),
            root.join("repo:stream"),
            root.join(".git/config"),
            root.join("path."),
        ] {
            assert!(normalize(&path).is_err(), "{path:?}");
        }
    }
}
