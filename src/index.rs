//! File name index.
//!
//! It lives on disk and is memory mapped only while the search bar is open, so it
//! costs no memory the rest of the time. Changes are not watched: Windows already
//! keeps a journal of them on NTFS drives, and Winland replays that journal when
//! search opens. No administrator rights, no service, no background scanning.

use crate::sys;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Memory::*;
use windows::core::PCWSTR;

const MAGIC: u64 = 0x3130_5849_4c4e_4957; // "WINLIX01"
pub const NONE: u32 = u32::MAX;
const MAX_ENTRIES: usize = 12_000_000;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Head {
    magic: u64,
    built: u64,
    entries: u32,
    names: u32,
    dirs: u32,
    vols: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Vol {
    letter: u32,
    root: u32,
    journal: u64,
    usn: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Dir {
    frn: u64,
    vol: u32,
    id: u32,
    first: u32,
    count: u32,
}

/// Lower case and unified letter shapes, byte length unchanged so that positions
/// in the folded text equal positions in the original.
pub fn fold(s: &str, out: &mut Vec<u8>) {
    for c in s.chars() {
        let f = match c {
            'A'..='Z' => c.to_ascii_lowercase(),
            '\0'..='\x7f' => c,
            'أ' | 'إ' | 'آ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            _ => {
                let mut l = c.to_lowercase();
                match (l.next(), l.next()) {
                    (Some(x), None) if x.len_utf8() == c.len_utf8() => x,
                    _ => c,
                }
            }
        };
        out.extend_from_slice(f.encode_utf8(&mut [0; 4]).as_bytes());
    }
}

pub fn folded(s: &str) -> String {
    let mut v = Vec::with_capacity(s.len());
    fold(s, &mut v);
    String::from_utf8(v).unwrap_or_default()
}

// ---- building ----------------------------------------------------------------

/// Folders that are listed themselves but not entered: huge, generated, or private
/// to Windows. Skipping them is what keeps results relevant.
fn skip_inside(name: &str, path: &str, attrs: u32) -> bool {
    const ANYWHERE: [&str; 13] = [
        "node_modules", ".git", ".svn", ".hg", "__pycache__", ".gradle", "$recycle.bin",
        "system volume information", "winsxs", "$windows.~bt", "$windows.~ws", "$winreagent", "windows.old",
    ];
    const IN_APPDATA: [&str; 12] = [
        "temp", "cache", "caches", "code cache", "gpucache", "cachestorage", "cacheddata", "inetcache",
        "packages", "crashpad", "service worker", "indexeddb",
    ];
    let n = name.to_ascii_lowercase();
    if ANYWHERE.contains(&n.as_str()) || attrs & 6 == 6 {
        return true;
    }
    if n == "windows" && path.len() == 3 {
        return true;
    }
    let p = path.to_ascii_lowercase();
    // What a compiler leaves behind. The finished program one level up stays findable.
    if ["deps", "incremental", "build", ".fingerprint"].contains(&n.as_str())
        && (p.ends_with("\\debug") || p.ends_with("\\release"))
    {
        return true;
    }
    p.contains("\\appdata") && IN_APPDATA.contains(&n.as_str())
}

struct Builder {
    parent: Vec<u32>,
    off: Vec<u32>,
    flags: Vec<u8>,
    names: Vec<u8>,
    dirs: Vec<Dir>,
    vols: Vec<Vol>,
}

impl Builder {
    fn push(&mut self, parent: u32, name: &str, dir: bool) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(parent);
        self.flags.push(dir as u8);
        self.off.push(self.names.len() as u32);
        self.names.extend_from_slice(name.as_bytes());
        self.names.push(0);
        id
    }
    fn path(&self, mut id: u32) -> String {
        let mut parts = vec![];
        while id != NONE {
            let o = self.off[id as usize] as usize;
            let e = self.names[o..].iter().position(|b| *b == 0).unwrap();
            parts.push(std::str::from_utf8(&self.names[o..o + e]).unwrap_or(""));
            id = self.parent[id as usize];
        }
        join(parts)
    }
}

fn join(mut parts: Vec<&str>) -> String {
    parts.reverse();
    if parts.len() == 1 { format!("{}\\", parts[0]) } else { parts.join("\\") }
}

/// Lists a directory with file ids, 64 KB at a time.
fn list(path: &str, buf: &mut [u64], mut f: impl FnMut(&str, u32, u32, u64)) -> bool {
    unsafe {
        let p = sys::wide(&format!("\\\\?\\{path}"));
        let Ok(h) = CreateFileW(
            &p,
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        ) else {
            return false;
        };
        let bytes = size_of_val(buf);
        while GetFileInformationByHandleEx(h, FileIdBothDirectoryInfo, buf.as_mut_ptr() as _, bytes as u32).is_ok() {
            let mut at = buf.as_ptr() as *const u8;
            loop {
                let e = &*(at as *const FILE_ID_BOTH_DIR_INFO);
                let n = std::slice::from_raw_parts(
                    std::ptr::addr_of!(e.FileName) as *const u16,
                    e.FileNameLength as usize / 2,
                );
                if n != [46] && n != [46, 46] {
                    f(&String::from_utf16_lossy(n), e.FileAttributes, e.EaSize, e.FileId as u64);
                }
                if e.NextEntryOffset == 0 {
                    break;
                }
                at = at.add(e.NextEntryOffset as usize);
            }
        }
        let _ = CloseHandle(h);
        true
    }
}

fn fixed_drives() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask >> i & 1 == 1)
        .map(|i| (b'A' + i as u8) as char)
        .filter(|l| unsafe { GetDriveTypeW(&sys::wide(&format!("{l}:\\"))) } == 3)
        .collect()
}

fn files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(sys::data_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("files-")))
        .collect();
    v.sort();
    v
}

/// Walks the drives and writes a fresh index. Runs on its own short-lived thread.
pub fn build(roots: Option<Vec<String>>, stop: &dyn Fn() -> bool) -> std::io::Result<usize> {
    let mut b = Builder { parent: vec![], off: vec![], flags: vec![], names: vec![], dirs: vec![], vols: vec![] };
    let mut queue: Vec<Dir> = vec![];
    let roots = roots.unwrap_or_else(|| fixed_drives().iter().map(|l| format!("{l}:")).collect());
    for r in &roots {
        let letter = r.chars().next().unwrap_or('C');
        // The journal position is taken first: anything changed during the walk is replayed.
        let j = Journal::open(letter).and_then(|j| j.state());
        let root = b.push(NONE, r, true);
        let frn = if r.len() == 2 { 0x0005_0000_0000_0005 } else { 0 };
        let vol = b.vols.len() as u32;
        let (journal, usn) = j.map_or((0, 0), |s| (s.UsnJournalID, s.NextUsn));
        b.vols.push(Vol { letter: letter as u32, root, journal, usn });
        queue.push(Dir { frn, vol, id: root, first: 0, count: 0 });
    }
    let mut buf = vec![0u64; 8192];
    let mut next = 0;
    // Breadth first, so the children of a folder are always next to each other.
    while next < queue.len() {
        let mut d = queue[next];
        next += 1;
        if next % 64 == 0 && stop() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let path = b.path(d.id);
        d.first = b.parent.len() as u32;
        let ok = list(&path, &mut buf, |name, attrs, tag, frn| {
            if b.parent.len() >= MAX_ENTRIES || b.names.len() > 1 << 31 {
                return;
            }
            let dir = attrs & 0x10 != 0;
            let id = b.push(d.id, name, dir);
            // Links can loop. Cloud folders (OneDrive) look like links but are real.
            let link = attrs & 0x400 != 0 && tag & 0xFFFF_0FFF != 0x9000_001A;
            if dir && !link && !skip_inside(name, &path, attrs) {
                queue.push(Dir { frn, vol: d.vol, id, first: 0, count: 0 });
            }
        });
        if ok {
            d.count = b.parent.len() as u32 - d.first;
        }
        b.dirs.push(d);
    }
    drop(queue);
    b.dirs.sort_unstable_by_key(|d| (d.vol, d.frn));
    b.off.push(b.names.len() as u32);

    let built = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let head = Head {
        magic: MAGIC,
        built,
        entries: b.parent.len() as u32,
        names: b.names.len() as u32,
        dirs: b.dirs.len() as u32,
        vols: b.vols.len() as u32,
    };
    let dir = sys::data_dir();
    let tmp = dir.join("building.tmp");
    {
        let mut w = std::io::BufWriter::with_capacity(1 << 16, std::fs::File::create(&tmp)?);
        fn raw<T: Copy>(v: &[T]) -> &[u8] {
            unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, size_of_val(v)) }
        }
        w.write_all(raw(&[head]))?;
        w.write_all(raw(&b.vols))?;
        w.write_all(raw(&b.dirs))?;
        w.write_all(raw(&b.parent))?;
        w.write_all(raw(&b.off))?;
        w.write_all(&b.names)?;
        let mut f = Vec::with_capacity(1 << 16);
        for n in b.names.split_inclusive(|c| *c == 0) {
            fold(std::str::from_utf8(n).unwrap_or(""), &mut f);
            if f.len() > 60000 {
                w.write_all(&f)?;
                f.clear();
            }
        }
        w.write_all(&f)?;
        w.write_all(&b.flags)?;
        w.flush()?;
    }
    let n = b.parent.len();
    drop(b);
    // A search may still hold the old file open, so the new one gets a new name.
    std::fs::rename(&tmp, dir.join(format!("files-{built:012}.idx")))?;
    let all = files();
    for old in &all[..all.len().saturating_sub(1)] {
        let _ = std::fs::remove_file(old);
    }
    Ok(n)
}

// ---- change journal ----------------------------------------------------------

struct Journal(HANDLE);

impl Drop for Journal {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Journal {
    fn open(letter: char) -> Option<Journal> {
        // Traverse access is all a normal user gets on a volume, and all this needs.
        let name = sys::wide(&format!("\\\\.\\{letter}:"));
        unsafe {
            CreateFileW(
                &name,
                (FILE_TRAVERSE | SYNCHRONIZE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
            .ok()
            .map(Journal)
        }
    }

    fn state(&self) -> Option<USN_JOURNAL_DATA_V0> {
        let mut s = USN_JOURNAL_DATA_V0::default();
        let mut n = 0;
        unsafe {
            DeviceIoControl(
                self.0,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some(&mut s as *mut _ as _),
                size_of_val(&s) as u32,
                Some(&mut n),
                None,
            )
            .ok()?;
        }
        Some(s)
    }

    /// Feeds every create, delete and rename since `usn` to `f`. Returns where to go on next time.
    fn replay(&self, id: u64, usn: i64, mut f: impl FnMut(&USN_RECORD_V2, &str)) -> Option<i64> {
        let s = self.state()?;
        if s.UsnJournalID != id || usn < s.FirstUsn {
            return None;
        }
        let mut q = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: usn,
            ReasonMask: USN_REASON_FILE_CREATE
                | USN_REASON_FILE_DELETE
                | USN_REASON_RENAME_OLD_NAME
                | USN_REASON_RENAME_NEW_NAME,
            UsnJournalID: id,
            ..Default::default()
        };
        let mut buf = vec![0u64; 8192];
        while q.StartUsn < s.NextUsn {
            let mut n = 0u32;
            unsafe {
                DeviceIoControl(
                    self.0,
                    FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                    Some(&q as *const _ as _),
                    size_of_val(&q) as u32,
                    Some(buf.as_mut_ptr() as _),
                    65536,
                    Some(&mut n),
                    None,
                )
                .ok()?;
                if n < 8 || buf[0] as i64 <= q.StartUsn {
                    break;
                }
                q.StartUsn = buf[0] as i64;
                let base = buf.as_ptr() as *const u8;
                let mut at = 8usize;
                while at + size_of::<USN_RECORD_V2>() <= n as usize {
                    let r = &*(base.add(at) as *const USN_RECORD_V2);
                    if r.RecordLength == 0 {
                        break;
                    }
                    if r.MajorVersion == 2 {
                        let name = std::slice::from_raw_parts(
                            base.add(at + r.FileNameOffset as usize) as *const u16,
                            r.FileNameLength as usize / 2,
                        );
                        f(r, &String::from_utf16_lossy(name));
                    }
                    at += r.RecordLength as usize;
                }
            }
        }
        Some(q.StartUsn)
    }
}

// ---- reading -----------------------------------------------------------------

struct Added {
    parent: u32,
    name: String,
    fold: String,
    dir: bool,
    alive: bool,
}

/// Everything that changed since the index was written.
#[derive(Default)]
struct Delta {
    /// Journal position reached on each drive.
    usn: Vec<i64>,
    gone: HashSet<u32>,
    /// Renamed folders: their children still point to the old entry.
    moved: HashMap<u32, u32>,
    added: Vec<Added>,
    added_dirs: HashMap<(u32, u64), u32>,
    by_frn: HashMap<(u32, u64), u32>,
}

/// The changes the last search read, with the build time of the index they belong to.
/// The next search continues from there instead of reading the journal from the start.
static KEPT: Mutex<Option<(u64, Delta)>> = Mutex::new(None);
/// More than this is not worth holding in memory between two searches.
const KEEP: usize = 10_000;

/// An open index and what changed since.
pub struct Index {
    view: *const u8,
    head: Head,
    at: [usize; 7],
    ch: Delta,
    /// False when at least one drive has no usable journal.
    pub live: bool,
}

// The view is read only and owned by this value.
unsafe impl Send for Index {}

impl Drop for Index {
    fn drop(&mut self) {
        if self.live && !self.ch.usn.is_empty() && self.delta() <= KEEP {
            *KEPT.lock().unwrap() = Some((self.head.built, std::mem::take(&mut self.ch)));
        }
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as *mut _ });
        }
    }
}

pub fn exists() -> bool {
    !files().is_empty()
}

impl Index {
    pub fn open() -> Option<Index> {
        files().iter().rev().find_map(|p| Index::map(p))
    }

    fn map(p: &Path) -> Option<Index> {
        unsafe {
            let h = CreateFileW(
                &sys::wide(&p.display().to_string()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .ok()?;
            let mut size = 0;
            let m = GetFileSizeEx(h, &mut size)
                .and_then(|_| CreateFileMappingW(h, None, PAGE_READONLY, 0, 0, PCWSTR::null()));
            let _ = CloseHandle(h);
            let m = m.ok()?;
            let v = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
            let _ = CloseHandle(m);
            if v.Value.is_null() {
                return None;
            }
            let len = size as usize;
            let mut i = Index {
                view: v.Value as *const u8,
                head: Head::default(),
                at: [0; 7],
                ch: Delta::default(),
                live: true,
            };
            if len < size_of::<Head>() {
                return None;
            }
            i.head = *(i.view as *const Head);
            let h = i.head;
            let n = h.entries as usize;
            let sizes = [
                h.vols as usize * size_of::<Vol>(),
                h.dirs as usize * size_of::<Dir>(),
                n * 4,
                (n + 1) * 4,
                h.names as usize,
                h.names as usize,
                n,
            ];
            let mut at = size_of::<Head>();
            for (k, s) in sizes.iter().enumerate() {
                i.at[k] = at;
                at += s;
            }
            (h.magic == MAGIC && at == len).then_some(i)
        }
    }

    fn arr<T>(&self, k: usize, n: usize) -> &[T] {
        unsafe { std::slice::from_raw_parts(self.view.add(self.at[k]) as *const T, n) }
    }
    fn vols(&self) -> &[Vol] {
        self.arr(0, self.head.vols as usize)
    }
    fn dirs(&self) -> &[Dir] {
        self.arr(1, self.head.dirs as usize)
    }
    fn parents(&self) -> &[u32] {
        self.arr(2, self.head.entries as usize)
    }
    fn offs(&self) -> &[u32] {
        self.arr(3, self.head.entries as usize + 1)
    }
    fn names(&self) -> &[u8] {
        self.arr(4, self.head.names as usize)
    }
    fn folds(&self) -> &[u8] {
        self.arr(5, self.head.names as usize)
    }

    pub fn age_secs(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()).saturating_sub(self.head.built)
    }

    pub fn delta(&self) -> usize {
        self.ch.added.len() + self.ch.gone.len()
    }

    fn slice<'a>(&'a self, arena: &'a [u8], id: u32) -> &'a str {
        let o = self.offs();
        let (a, b) = (o[id as usize] as usize, o[id as usize + 1] as usize);
        arena.get(a..b.saturating_sub(1)).and_then(|s| std::str::from_utf8(s).ok()).unwrap_or("")
    }

    pub fn name(&self, id: u32) -> &str {
        match id.checked_sub(self.head.entries) {
            Some(i) => &self.ch.added[i as usize].name,
            None => self.slice(self.names(), id),
        }
    }

    pub fn is_dir(&self, id: u32) -> bool {
        match id.checked_sub(self.head.entries) {
            Some(i) => self.ch.added[i as usize].dir,
            None => self.arr::<u8>(6, self.head.entries as usize)[id as usize] == 1,
        }
    }

    /// Full path, or None when it or a folder above it no longer exists.
    pub fn path(&self, mut id: u32) -> Option<String> {
        let mut parts = vec![];
        while id != NONE {
            if let Some(n) = self.ch.moved.get(&id) {
                id = *n;
            }
            if self.ch.gone.contains(&id) || parts.len() > 200 {
                return None;
            }
            parts.push(self.name(id));
            id = match id.checked_sub(self.head.entries) {
                Some(i) => {
                    let a = &self.ch.added[i as usize];
                    if !a.alive {
                        return None;
                    }
                    a.parent
                }
                None => self.parents()[id as usize],
            };
        }
        Some(join(parts))
    }

    fn dir_id(&self, vol: u32, frn: u64) -> Option<(u32, Option<Dir>)> {
        if let Some(i) = self.ch.added_dirs.get(&(vol, frn)) {
            return Some((*i, None));
        }
        let d = self.dirs();
        let k = d.binary_search_by_key(&(vol, frn), |d| (d.vol, d.frn)).ok()?;
        Some((d[k].id, Some(d[k])))
    }

    /// Applies one journal record.
    fn change(&mut self, vol: u32, frn: u64, parent: u64, reason: u32, dir: bool, name: &str) {
        let removes = reason & USN_REASON_FILE_DELETE != 0
            || (reason & USN_REASON_RENAME_OLD_NAME != 0 && reason & USN_REASON_RENAME_NEW_NAME == 0);
        let Some((pid, pdir)) = self.dir_id(vol, parent) else { return };
        if removes {
            if let Some(i) = self.ch.by_frn.get(&(vol, frn)) {
                let a = &mut self.ch.added[(*i - self.head.entries) as usize];
                if a.name == name {
                    a.alive = false;
                }
            }
            // The folder may be an old one that was renamed: look at its original children.
            let base = pdir.or_else(|| {
                let d = self.dirs();
                d.binary_search_by_key(&(vol, parent), |d| (d.vol, d.frn)).ok().map(|k| d[k])
            });
            if let Some(d) = base {
                let hit = (d.first..d.first + d.count)
                    .find(|i| *i < self.head.entries && !self.ch.gone.contains(i) && self.slice(self.names(), *i) == name);
                if let Some(i) = hit {
                    self.ch.gone.insert(i);
                }
            }
            return;
        }
        if let Some(i) = self.ch.by_frn.get(&(vol, frn)) {
            let i = (*i - self.head.entries) as usize;
            if self.ch.added[i].alive && self.ch.added[i].name == name && self.ch.added[i].parent == pid {
                return;
            }
        } else if let Some(d) = pdir {
            // Journal records repeat. Ignore a create we already have in the base.
            let known = (d.first..d.first + d.count)
                .any(|i| i < self.head.entries && !self.ch.gone.contains(&i) && self.slice(self.names(), i) == name);
            if known {
                return;
            }
        }
        let id = self.head.entries + self.ch.added.len() as u32;
        self.ch.added.push(Added { parent: pid, name: name.into(), fold: folded(name), dir, alive: true });
        self.ch.by_frn.insert((vol, frn), id);
        if dir {
            if let Some((old, _)) = self.dir_id(vol, frn) {
                self.ch.gone.remove(&old);
                self.ch.moved.insert(old, id);
            }
            self.ch.added_dirs.insert((vol, frn), id);
        }
    }

    /// Brings the index up to date. Usually a few milliseconds.
    pub fn catch_up(&mut self) {
        if let Some((built, d)) = KEPT.lock().unwrap().take()
            && built == self.head.built
        {
            self.ch = d;
        }
        let vols = self.vols().to_vec();
        if self.ch.usn.len() != vols.len() {
            self.ch = Delta { usn: vols.iter().map(|v| v.usn).collect(), ..Default::default() };
        }
        for (v, vol) in vols.into_iter().enumerate() {
            let letter = char::from_u32(vol.letter).unwrap_or('C');
            let end = Journal::open(letter).filter(|_| vol.journal != 0).and_then(|j| {
                j.replay(vol.journal, self.ch.usn[v], |r, name| {
                    let dir = r.FileAttributes & 0x10 != 0;
                    self.change(v as u32, r.FileReferenceNumber, r.ParentFileReferenceNumber, r.Reason, dir, name)
                })
            });
            match end {
                Some(e) => self.ch.usn[v] = e,
                None => self.live = false,
            }
        }
    }

    /// Calls `f` with every entry whose folded name contains `needle`.
    pub fn find(&self, needle: &str, mut f: impl FnMut(u32, &str)) {
        if needle.is_empty() {
            return;
        }
        let folds = self.folds();
        let offs = self.offs();
        let finder = memchr::memmem::Finder::new(needle.as_bytes());
        let (mut at, mut id) = (0usize, 0usize);
        while let Some(p) = folds.get(at..).and_then(|s| finder.find(s)) {
            let hit = at + p;
            // Matches come in order: search forward from the last one.
            let mut step = 1;
            while id + step < offs.len() && offs[id + step] as usize <= hit {
                step *= 2;
            }
            let hi = (id + step).min(offs.len());
            id += offs[id..hi].partition_point(|o| *o as usize <= hit) - 1;
            if id >= self.head.entries as usize {
                break;
            }
            if !self.ch.gone.contains(&(id as u32)) && !self.ch.moved.contains_key(&(id as u32)) {
                f(id as u32, self.slice(folds, id as u32));
            }
            at = offs[id + 1] as usize;
            if at <= hit {
                break; // damaged file
            }
        }
        for (i, a) in self.ch.added.iter().enumerate() {
            if a.alive && a.fold.contains(needle) {
                f(self.head.entries + i as u32, &a.fold);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: u32 = USN_REASON_FILE_CREATE;
    const D: u32 = USN_REASON_FILE_DELETE;
    const OLD: u32 = USN_REASON_RENAME_OLD_NAME;
    const NEW: u32 = USN_REASON_RENAME_NEW_NAME;

    #[test]
    fn fold_keeps_length_and_unifies() {
        for s in ["Report FINAL.PDF", "إجازة الأسرة.docx", "İstanbul ẞ É", "日本語", "ПРИВЕТ"] {
            assert_eq!(folded(s).len(), s.len(), "{s}");
        }
        assert_eq!(folded("إجازة"), folded("اجازه"));
        assert_eq!(folded("ПРИВЕТ"), "привет");
    }

    #[test]
    fn compiler_leftovers_are_skipped() {
        assert!(skip_inside("deps", "C:\\code\\app-target\\release", 0x10));
        assert!(!skip_inside("deps", "C:\\code\\app", 0x10));
        assert!(!skip_inside("release", "C:\\code\\app\\target", 0x10));
    }

    #[test]
    fn build_search_and_follow_changes() {
        let root = std::env::temp_dir().join(format!("winland-test-{}", std::process::id()));
        for f in ["docs/Annual Report 2025.pdf", "docs/old/notes.txt", "node_modules/x/report.js", "تقرير.docx"] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let n = build(Some(vec![root.display().to_string()]), &|| false).unwrap();
        // root, docs, report, old, notes, node_modules, arabic file. Not node_modules' content.
        assert_eq!(n, 7);
        let mut ix = Index::open().unwrap();
        let find = |ix: &Index, q: &str| {
            let mut v = vec![];
            ix.find(&folded(q), |id, _| v.extend(ix.path(id).map(|p| p[root.display().to_string().len()..].to_owned())));
            v.sort();
            v
        };
        assert_eq!(find(&ix, "REPORT"), ["\\docs\\Annual Report 2025.pdf"]);
        assert_eq!(find(&ix, "تقرير"), ["\\تقرير.docx"]);
        assert_eq!(find(&ix, "o").len(), 7);

        let frn = |ix: &Index, name: &str| ix.dirs().iter().find(|d| ix.name(d.id) == name).unwrap().frn;
        let (docs, old) = (frn(&ix, "docs"), frn(&ix, "old"));
        // New file, reported twice as the journal does.
        ix.change(0, 900, docs, C, false, "budget.xlsx");
        ix.change(0, 900, docs, C | 0x2, false, "budget.xlsx");
        assert_eq!(find(&ix, "budget"), ["\\docs\\budget.xlsx"]);
        // Rename it.
        ix.change(0, 900, docs, OLD, false, "budget.xlsx");
        ix.change(0, 900, docs, NEW, false, "Budget v2.xlsx");
        assert_eq!(find(&ix, "budget"), ["\\docs\\Budget v2.xlsx"]);
        // Rename a folder: files inside follow.
        ix.change(0, old, docs, OLD, true, "old");
        ix.change(0, old, docs, NEW, true, "archive");
        assert_eq!(find(&ix, "notes"), ["\\docs\\archive\\notes.txt"]);
        assert_eq!(find(&ix, "archive"), ["\\docs\\archive"]);
        assert!(find(&ix, "old").is_empty());
        // Delete a file inside the renamed folder.
        ix.change(0, 901, old, D, false, "notes.txt");
        assert!(find(&ix, "notes").is_empty());
        // Delete a base file.
        ix.change(0, 902, docs, D, false, "Annual Report 2025.pdf");
        assert!(find(&ix, "report").is_empty());
        // Unknown parents (skipped folders) are ignored.
        ix.change(0, 903, 123456789, C, false, "report.js");
        assert!(find(&ix, "report").is_empty());
        // The next search goes on from what this one had read.
        ix.ch.usn = vec![0];
        drop(ix);
        let mut ix = Index::open().unwrap();
        assert_eq!(find(&ix, "report").len(), 1);
        ix.ch = KEPT.lock().unwrap().take().unwrap().1;
        assert!(find(&ix, "report").is_empty());
        assert_eq!(find(&ix, "budget"), ["\\docs\\Budget v2.xlsx"]);
        drop(ix);
        for p in files() {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
