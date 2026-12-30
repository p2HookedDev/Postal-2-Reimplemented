use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use bevy::tasks::{IoTaskPool, Task, block_on};
use p2_unreal::{SaveGame, TravelUrl, save_file_name};

pub fn save_dir() -> Option<PathBuf> {
    Some(p2_host::game_dir::game_folder()?.join("Save"))
}

fn save_file(dir: Option<PathBuf>, slot: i32) -> std::io::Result<PathBuf> {
    Ok(dir.ok_or_else(|| std::io::Error::other("no game folder"))?.join(save_file_name(slot)))
}

pub fn load_slot(url: &str) -> Option<i32> {
    TravelUrl::parse(url).options.iter().find_map(|option| {
        let (key, value) = option.split_once('=')?;
        key.trim().eq_ignore_ascii_case("load").then(|| value.trim().parse().ok()).flatten()
    })
}

pub fn read(slot: i32) -> std::io::Result<Vec<u8>> {
    finish_writes();
    std::fs::read(save_file(save_dir(), slot)?)
}

pub fn saved_map(slot: i32) -> Option<String> {
    finish_writes();
    let mut start = Vec::new();
    std::fs::File::open(save_file(save_dir(), slot).ok()?).ok()?.take(4096).read_to_end(&mut start).ok()?;
    p2_unreal::save_map(&start).ok()
}

static LAST_WRITE: Mutex<Option<Task<()>>> = Mutex::new(None);

pub fn write(slot: i32, dir: Option<PathBuf>, save: Box<SaveGame>) {
    let mut last = LAST_WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let before = last.take();
    *last = Some(IoTaskPool::get().spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        if catch_unwind(AssertUnwindSafe(|| write_now(slot, dir, &save))).is_err() {
            bevy::log::warn!("save game: slot {slot} not written: the writer panicked");
        }
    }));
}

pub fn finish_writes() {
    let mut last = LAST_WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(last) = last.take() {
        block_on(last);
    }
}

fn write_now(slot: i32, dir: Option<PathBuf>, save: &SaveGame) {
    let started = std::time::Instant::now();
    let written = save_file(dir, slot).and_then(|file| {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = save.encode().map_err(std::io::Error::other)?;
        let temp = file.with_extension("tmp");
        std::fs::write(&temp, &data)?;
        std::fs::rename(&temp, &file)?;
        Ok(data.len())
    });
    match written {
        Ok(bytes) => bevy::log::info!("save game: slot {slot}, {} KB, written in {:?}", bytes / 1024, started.elapsed()),
        Err(error) => bevy::log::warn!("save game: slot {slot} not written: {error}"),
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-host/saves.rs"]
mod tests;
