use crate::*;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FileStamp {
    size: u64,
    modified: i64,
    changed: i64,
    volume: u32,
    file_id: u64,
}

pub(crate) fn file_stamp(path: &Path) -> Option<FileStamp> {
    use std::mem::MaybeUninit;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };

    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let handle = file.as_raw_handle();
    let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    let mut times = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    // Both APIs initialize their output buffers on success. Read them using the same handle.
    let (info, times) = unsafe {
        if GetFileInformationByHandle(handle, info.as_mut_ptr()) == 0
            || GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                times.as_mut_ptr().cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return None;
        }
        (info.assume_init(), times.assume_init())
    };
    let file_id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if times.ChangeTime == 0
        || file_id == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return None;
    }
    Some(FileStamp {
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        modified: times.LastWriteTime,
        changed: times.ChangeTime,
        volume: info.dwVolumeSerialNumber,
        file_id,
    })
}

#[derive(Clone)]
struct VerifiedFile {
    root: PathBuf,
    sha256: String,
    stamp: FileStamp,
}

#[derive(Default)]
pub(crate) struct FileVerification {
    files: Mutex<HashMap<PathBuf, VerifiedFile>>,
    uncacheable: AtomicBool,
}

type VerifiedFiles = HashMap<PathBuf, VerifiedFile>;
static VERIFIED_INSTALLATION: Mutex<Option<(String, Arc<VerifiedFiles>)>> = Mutex::new(None);

pub(crate) fn verification_cache_key(
    data_directory: &Path,
    checkpoint: &Value,
    channel: &Value,
) -> String {
    let identity = json!([data_directory, checkpoint, channel]);
    format!("{:x}", Sha256::digest(identity.to_string().as_bytes()))
}

impl FileVerification {
    pub(crate) fn for_launch(key: &str, checkpoint_complete: bool) -> Self {
        if checkpoint_complete {
            let cached = VERIFIED_INSTALLATION.lock().ok().and_then(|entry| {
                let (saved_key, files) = entry.as_ref()?;
                (saved_key == key).then(|| Arc::clone(files))
            });
            if let Some(files) = cached.filter(|files| all_files_unchanged(files)) {
                return Self {
                    files: Mutex::new((*files).clone()),
                    ..Self::default()
                };
            }
        }
        Self::default()
    }

    pub(crate) fn publish(self, key: String) {
        if let (false, Ok(files)) = (self.uncacheable.into_inner(), self.files.into_inner()) {
            if let Ok(mut cached) = VERIFIED_INSTALLATION.lock() {
                *cached = Some((key, Arc::new(files)));
            }
        }
    }

    pub(crate) fn forget_under(&self, root: &Path) {
        if let Ok(mut files) = self.files.lock() {
            files.retain(|path, _| !path.starts_with(root));
        }
    }

    pub(crate) fn check(&self, root: &Path, path: &Path, descriptor: &Value) -> Result<(), String> {
        if self.matches_verified_file(root, path, descriptor) {
            return Ok(());
        }
        let size = descriptor_size(descriptor, "size")?;
        let sha256 = descriptor_required_sha256(descriptor, "관리 파일")?;

        ensure_safe_profile_path(root, path)?;
        let before = file_stamp(path);
        let actual_size = before.as_ref().map(|stamp| stamp.size).or_else(|| {
            let metadata = fs::symlink_metadata(path).ok()?;
            (metadata.is_file() && !is_profile_link(&metadata)).then_some(metadata.len())
        });
        if actual_size != Some(size) || !checksum_matches(path, sha256, ChecksumAlgorithm::Sha256) {
            return Err(format!(
                "관리 파일 무결성 검증에 실패했습니다: {}",
                display_path(path)
            ));
        }
        if let Some(stamp) = before {
            if file_stamp(path).as_ref() != Some(&stamp) {
                return Err(format!(
                    "검증 도중 관리 파일이 변경되었습니다: {}",
                    display_path(path)
                ));
            }
            if let Ok(mut files) = self.files.lock() {
                files.insert(
                    path.to_path_buf(),
                    VerifiedFile {
                        root: root.to_path_buf(),
                        sha256: sha256.to_string(),
                        stamp,
                    },
                );
            }
        } else {
            self.uncacheable.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    pub(crate) fn matches_verified_file(
        &self,
        root: &Path,
        path: &Path,
        descriptor: &Value,
    ) -> bool {
        let entry = self
            .files
            .lock()
            .ok()
            .and_then(|files| files.get(path).cloned());
        entry.is_some_and(|entry| {
            entry.root == root
                && Some(entry.stamp.size) == descriptor.get("size").and_then(Value::as_u64)
                && Some(entry.sha256.as_str()) == descriptor.get("sha256").and_then(Value::as_str)
                && ensure_safe_profile_path(root, path).is_ok()
                && file_stamp(path).as_ref() == Some(&entry.stamp)
        })
    }
}

fn all_files_unchanged(files: &VerifiedFiles) -> bool {
    enum Check<'a> {
        Directory(&'a Path),
        File(&'a Path, &'a VerifiedFile),
    }
    let mut directories = HashSet::new();
    let mut checks = Vec::with_capacity(files.len());
    for (path, entry) in files {
        for directory in path.ancestors().skip(1) {
            if !directories.insert((&entry.root, directory)) {
                break;
            }
            checks.push(Check::Directory(directory));
            if directory == entry.root {
                break;
            }
        }
        checks.push(Check::File(path, entry));
    }
    verify_files_in_parallel(&checks, |check| {
        let unchanged = match check {
            Check::Directory(path) => fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.is_dir() && !is_profile_link(&metadata)),
            Check::File(path, entry) => {
                // An active copy takes precedence over a previously verified disabled mod.
                let active_copy_appeared = path.extension().is_some_and(|extension| extension == "disabled")
                    && !matches!(fs::symlink_metadata(path.with_extension("")), Err(error) if error.kind() == io::ErrorKind::NotFound);
                // Windows can report the same change time for two writes in one clock tick.
                // Never carry a cached integrity decision into a new launch based on timestamps.
                !active_copy_appeared
                    && ensure_safe_profile_path(&entry.root, path).is_ok()
                    && file_stamp(path).as_ref() == Some(&entry.stamp)
                    && checksum_matches(path, &entry.sha256, ChecksumAlgorithm::Sha256)
                    && file_stamp(path).as_ref() == Some(&entry.stamp)
            }
        };
        unchanged.then_some(()).ok_or_else(String::new)
    }).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_file_stamps_do_not_replace_a_hash_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jar");
        fs::write(&path, b"valid").unwrap();
        let sha256 = sha256_file(&path).unwrap();
        fs::write(&path, b"wrong").unwrap();
        let stamp = file_stamp(&path).unwrap();
        let entry = VerifiedFile {
            root: dir.path().to_owned(),
            sha256,
            stamp,
        };
        assert!(!all_files_unchanged(&HashMap::from([(path, entry)])));
    }

    #[test]
    fn one_changed_file_invalidates_the_whole_snapshot_even_if_size_and_mtime_match() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let a = root.join("a.jar");
        let b = root.join("b.dll");
        for path in [&a, &b] {
            fs::write(path, b"valid").unwrap();
        }
        let descriptor = json!({"size": 5, "sha256": sha256_file(&a).unwrap()});
        let verification = FileVerification::default();
        for path in [&a, &b] {
            verification.check(root, path, &descriptor).unwrap();
        }
        let key = directory.path().to_string_lossy().into_owned();
        verification.publish(key.clone());
        assert_eq!(
            FileVerification::for_launch(&key, true)
                .files
                .lock()
                .unwrap()
                .len(),
            2
        );
        assert!(FileVerification::for_launch(&key, false)
            .files
            .lock()
            .unwrap()
            .is_empty());

        let modified = fs::metadata(&b).unwrap().modified().unwrap();
        fs::write(&b, b"wrong").unwrap();
        File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(fs::metadata(&b).unwrap().modified().unwrap(), modified);
        let after = FileVerification::for_launch(&key, true);
        assert!(after.files.lock().unwrap().is_empty());
        assert!(after.check(root, &b, &descriptor).is_err());
    }
}
