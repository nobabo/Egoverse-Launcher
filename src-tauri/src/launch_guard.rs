use crate::*;

// Acquire before scheduling blocking work so the queue itself stays bounded.
pub(crate) struct WorkPermit(&'static AtomicU32);

impl WorkPermit {
    pub(crate) fn acquire(active: &'static AtomicU32, limit: u32) -> Option<Self> {
        active
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < limit).then(|| n + 1)
            })
            .ok()
            .map(|_| Self(active))
    }
}

impl Drop for WorkPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) struct LaunchPermit<'a>(&'a AtomicBool);

impl<'a> LaunchPermit<'a> {
    pub(crate) fn acquire(pending: &'a AtomicBool) -> Option<Self> {
        pending
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(pending))
    }
}

impl Drop for LaunchPermit<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn open_game_profile_lock(path: &Path) -> Result<File, String> {
    ensure_local_path(path)?;
    ensure_parent_dir(path)?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| io_error("프로필 잠금 파일을 열지 못했습니다", path, error))
}

pub(crate) fn lock_game_profile(path: &Path) -> Result<File, String> {
    let file = open_game_profile_lock(path)?;
    file.try_lock().map_err(|_| {
        "다른 런처가 게임 프로필을 사용 중입니다. 기존 실행을 종료한 뒤 다시 시도해 주세요."
            .to_string()
    })?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_limit_is_released_on_drop() {
        static ACTIVE: AtomicU32 = AtomicU32::new(0);
        let first = WorkPermit::acquire(&ACTIVE, 2).unwrap();
        let _second = WorkPermit::acquire(&ACTIVE, 2).unwrap();
        assert!(WorkPermit::acquire(&ACTIVE, 2).is_none());
        drop(first);
        assert!(WorkPermit::acquire(&ACTIVE, 2).is_some());
    }

    #[test]
    fn launch_permit_rejects_overlap_and_recovers_after_unwind() {
        let pending = AtomicBool::new(false);
        let _ = std::panic::catch_unwind(|| {
            let _permit = LaunchPermit::acquire(&pending).unwrap();
            assert!(LaunchPermit::acquire(&pending).is_none());
            panic!("simulated launch failure");
        });
        assert!(LaunchPermit::acquire(&pending).is_some());
    }

    #[test]
    fn independent_file_handles_cannot_lock_the_same_profile() {
        let root =
            std::env::temp_dir().join(format!("egoverse-lock-{}-{}", std::process::id(), now_ms()));
        let path = root.join("profile.lock");
        let first = lock_game_profile(&path).unwrap();
        assert!(lock_game_profile(&path).is_err());
        drop(first);
        drop(lock_game_profile(&path).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
