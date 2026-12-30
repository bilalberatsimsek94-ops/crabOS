//! RAMFS: tamamen bellekte, tek kilid altinda calisan basit dosya sistemi.
//!
//! - Dugum arenasi: `Vec<Node>` (id = indeks). Silinen dugum tombstone olur;
//!   id'ler hic yeniden kullanilmaz, boylece referanslar asla sasirmaz.
//! - Yol cozumu: mutlak/goreli, "." ve ".." destekli; sembolik bag yok.
//! - `/proc` altindaki dosyalar CANLIDIR: her okumada uretecin kendisi calisir.
//! - Multiboot modulleri (QEMU `-initrd`) `/boot/<isim>` olarak baglanir.
//!
//! Kilit notu: `/proc` uretecleri FS kilidi SERBEST birakildiktan SONRA
//! cagrilir (uretec baska alt sistem kilidi alabilir — olu kilit riski yok).

use crate::arch::x86_64::cpu::SpinIrqSafe;
use alloc::format;
use alloc::string::ToString;
use alloc::vec::Vec;

/// Toplam dugum kapasitesi (tombstone'lar dahil).
const MAX_NODES: usize = 512;
const MAX_NAME: usize = 31;
/// /boot'a kopyalanacak en buyuk modul boyutu.
const MAX_MODULE: usize = 16 * 1024 * 1024;

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Kind {
    Dir,
    File,
    /// canli /proc dosyasi: icerik her okumada ureten
    Dyn,
    /// silinmis dugum (tombstone)
    Free,
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum FsError {
    NotFound,
    Exists,
    NotDir,
    IsDir,
    NotEmpty,
    BadName,
    ReadOnly,
    Full,
}

pub fn errstr(e: FsError) -> &'static str {
    match e {
        FsError::NotFound => "boyle bir yol yok",
        FsError::Exists => "bu isim zaten var",
        FsError::NotDir => "dizin bekleniyordu",
        FsError::IsDir => "bu bir dizin",
        FsError::NotEmpty => "dizin bos degil",
        FsError::BadName => "gecersiz isim/yol",
        FsError::ReadOnly => "salt-okunur (canli /proc dosyasi)",
        FsError::Full => "dosya sistemi dolu",
    }
}

pub type FsResult<T> = Result<T, FsError>;

pub struct Node {
    pub name: Vec<u8>,
    pub kind: Kind,
    pub data: Vec<u8>,
    pub children: Vec<usize>,
    pub parent: usize,
    gen: Option<fn() -> Vec<u8>>,
}

impl Node {
    fn plain(name: &str, kind: Kind, parent: usize) -> Node {
        Node {
            name: name.as_bytes().to_vec(),
            kind,
            data: Vec::new(),
            children: Vec::new(),
            parent,
            gen: None,
        }
    }
}

pub struct Fs {
    nodes: Vec<Node>,
    cwd: usize,
    cmdline: Vec<u8>,
}

static FS: SpinIrqSafe<Fs> = SpinIrqSafe::new(Fs {
    nodes: Vec::new(),
    cwd: 0,
    cmdline: Vec::new(),
});

// ---------------------------------------------------------------------------
// Ic yardimcilar (FS kilidi altinda)
// ---------------------------------------------------------------------------

fn valid_name(n: &[u8]) -> bool {
    !n.is_empty() && n.len() <= MAX_NAME && !n.contains(&b'/') && !n.contains(&0)
}

impl Fs {
    fn add(&mut self, node: Node) -> FsResult<usize> {
        if self.nodes.len() >= MAX_NODES {
            return Err(FsError::Full);
        }
        let id = self.nodes.len();
        self.nodes.push(node);
        Ok(id)
    }

    fn child(&self, dir: usize, name: &[u8]) -> Option<usize> {
        let d = &self.nodes[dir];
        d.children.iter().copied().find(|&c| self.nodes[c].kind != Kind::Free && self.nodes[c].name == name)
    }

    /// `path` bilesenlerini `from` dizininden coz; hedefin kendisini dondurur.
    fn resolve_from(&self, from: usize, path: &str) -> FsResult<usize> {
        let mut cur = from;
        for comp in path.split('/').filter(|s| !s.is_empty()) {
            match comp {
                "." => {}
                ".." => cur = self.nodes[cur].parent,
                name => {
                    if self.nodes[cur].kind != Kind::Dir {
                        return Err(FsError::NotDir);
                    }
                    cur = self.child(cur, name.as_bytes()).ok_or(FsError::NotFound)?;
                }
            }
        }
        Ok(cur)
    }

    fn resolve(&self, path: &str) -> FsResult<usize> {
        let from = if path.starts_with('/') { 0 } else { self.cwd };
        self.resolve_from(from, path)
    }

    /// `(ebeveyn-yol-bilesenleri, son-isim)` ayir. "/a" -> ("", "a").
    fn split_last<'a>(path: &'a str) -> Option<(&'a str, &'a str)> {
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return None; // kok
        }
        let idx = trimmed.rfind('/')?;
        Some((&trimmed[..idx], &trimmed[idx + 1..]))
    }

    fn resolve_parent<'a>(&self, path: &'a str) -> FsResult<(usize, &'a str)> {
        let (parent_path, name) = Fs::split_last(path).ok_or(FsError::BadName)?;
        if !valid_name(name.as_bytes()) {
            return Err(FsError::BadName);
        }
        let from = if path.starts_with('/') || parent_path.starts_with('/') {
            0
        } else {
            self.cwd
        };
        let parent = self.resolve_from(from, parent_path)?;
        if self.nodes[parent].kind != Kind::Dir {
            return Err(FsError::NotDir);
        }
        Ok((parent, name))
    }

    #[inline(never)]
    fn create_child(&mut self, parent: usize, name: &str, kind: Kind, gen: Option<fn() -> Vec<u8>>) -> FsResult<usize> {
        if self.child(parent, name.as_bytes()).is_some() {
            return Err(FsError::Exists);
        }
        let id = self.add(Node {
            name: name.as_bytes().to_vec(),
            kind,
            data: Vec::new(),
            children: Vec::new(),
            parent,
            gen,
        })?;
        self.nodes[parent].children.push(id);
        Ok(id)
    }

    #[inline(never)]
    fn mkdir_at(&mut self, path: &str) -> FsResult<usize> {
        let (parent, name) = self.resolve_parent(path)?;
        self.create_child(parent, name, Kind::Dir, None)
    }

    #[inline(never)]
    fn write_at(&mut self, path: &str, bytes: &[u8]) -> FsResult<usize> {
        let (parent, name) = self.resolve_parent(path)?;
        let id = match self.child(parent, name.as_bytes()) {
            Some(id) => match self.nodes[id].kind {
                Kind::File => id,
                Kind::Dir => return Err(FsError::IsDir),
                Kind::Dyn => return Err(FsError::ReadOnly),
                Kind::Free => unreachable!(),
            },
            None => self.create_child(parent, name, Kind::File, None)?,
        };
        self.nodes[id].data.clear();
        self.nodes[id].data.extend_from_slice(bytes);
        Ok(id)
    }

    #[inline(never)]
    fn remove_at(&mut self, path: &str) -> FsResult<()> {
        let id = self.resolve(path)?;
        if id == 0 {
            return Err(FsError::IsDir); // kok silinmez
        }
        if self.nodes[id].kind == Kind::Dir && !self.nodes[id].children.is_empty() {
            return Err(FsError::NotEmpty);
        }
        let parent = self.nodes[id].parent;
        self.nodes[id].kind = Kind::Free;
        self.nodes[id].data = Vec::new();
        self.nodes[id].children.clear();
        self.nodes[id].gen = None;
        if let Some(pos) = self.nodes[parent].children.iter().position(|&c| c == id) {
            self.nodes[parent].children.swap_remove(pos);
        }
        Ok(())
    }

    fn pwd(&self) -> Vec<u8> {
        let mut parts: Vec<Vec<u8>> = Vec::new();
        let mut cur = self.cwd;
        while cur != 0 {
            parts.push(self.nodes[cur].name.clone());
            cur = self.nodes[cur].parent;
        }
        let mut out = Vec::new();
        while let Some(p) = parts.pop() {
            out.push(b'/');
            out.extend_from_slice(&p);
        }
        if out.is_empty() {
            out.push(b'/');
        }
        out
    }
}

// ---------------------------------------------------------------------------
/// `ls` girdisi
pub struct Entry {
    pub name: Vec<u8>,
    pub kind: Kind,
    pub size: usize,
}

// ---------------------------------------------------------------------------
// Genel API (hepsi FS kilidini kendi icinde alir/birakir)
// ---------------------------------------------------------------------------

/// Dosya sistemini kur: /etc/motd, /proc (canli), /boot.
#[inline(never)]
pub fn init(cmdline: &str) {
    let mut fs = FS.lock();
    if !fs.nodes.is_empty() {
        return; // ikinci kez cagirma
    }
    let root = fs
        .add(Node::plain("", Kind::Dir, 0))
        .expect("fs: kok olusamadi");
    fs.cwd = root;
    fs.cmdline = cmdline.as_bytes().to_vec();

    let etc = fs.create_child(0, "etc", Kind::Dir, None).unwrap();
    let boot = fs.create_child(0, "boot", Kind::Dir, None).unwrap();
    let proc = fs.create_child(0, "proc", Kind::Dir, None).unwrap();

    let motd = fs.create_child(etc, "motd", Kind::File, None).unwrap();
    fs.nodes[motd].data = b"crabOS: saf Rust, sifir harici crate. 'help' ile basla.\n".to_vec();

    // canli /proc dosyalari
    for (name, g) in [
        ("mem", gen_mem as fn() -> Vec<u8>),
        ("uptime", gen_uptime),
        ("ps", gen_ps),
        ("cmdline", gen_cmdline),
        ("motd", gen_proc_motd),
    ] {
        let id = fs.create_child(proc, name, Kind::Dyn, Some(g)).unwrap();
        let _ = id;
    }
    let _ = boot;
}

/// Multiboot modullerini (/initrd) /boot/<isim> altina kopyala.
#[inline(never)]
pub fn mount_modules(mods: &[crate::arch::x86_64::boot::Module]) {
    if mods.is_empty() {
        return;
    }
    let boot = {
        let fs = FS.lock();
        fs.resolve("/boot").unwrap_or(0)
    };
    for (i, m) in mods.iter().enumerate() {
        let len = m.end.saturating_sub(m.start).min(MAX_MODULE);
        let name = if m.name.is_empty() {
            format!("mod{}.bin", i)
        } else {
            // isimde '/' olmasin (QEMU tam yol verebiliyor)
            m.name.rsplit(['/', '\\']).next().unwrap_or("mod.bin").to_string()
        };
        // SAFETY: modul araligi boot sirasinda loader'in ayirdigi fiziksel bellek;
        // ilk 1 GiB eslemeli, QEMU -initrd yukari yukuk yukler.
        let data = unsafe { alloc::vec::Vec::from(core::slice::from_raw_parts(m.start as *const u8, len)) };
        let mut fs = FS.lock();
        if let Ok(id) = fs.create_child(boot, &name, Kind::File, None) {
            fs.nodes[id].data = data;
        }
    }
    let total: usize = mods.iter().map(|m| m.end.saturating_sub(m.start).min(MAX_MODULE)).sum();
    let _ = FS.lock().write_at("/boot/MODULES.TXT", format!("{} modul baglandi (toplam {} bayt)\n", mods.len(), total).as_bytes());
}

#[inline(never)]
pub fn mkdir(path: &str) -> FsResult<usize> {
    FS.lock().mkdir_at(path)
}

#[inline(never)]
pub fn write(path: &str, bytes: &[u8]) -> FsResult<usize> {
    FS.lock().write_at(path, bytes)
}

#[inline(never)]
pub fn read(path: &str) -> FsResult<Vec<u8>> {
    let dyn_gen = {
        let fs = FS.lock();
        let id = fs.resolve(path)?;
        let n = &fs.nodes[id];
        match n.kind {
            Kind::Dir => return Err(FsError::IsDir),
            Kind::File => return Ok(n.data.clone()),
            Kind::Dyn => n.gen,
            Kind::Free => return Err(FsError::NotFound),
        }
    };
    // Kilit birakildi: uretec baska kilitlere (SCHED/HEAP) serbestce girebilir.
    Ok(dyn_gen.map(|f| f()).unwrap_or_default())
}

#[inline(never)]
pub fn remove(path: &str) -> FsResult<()> {
    FS.lock().remove_at(path)
}

#[inline(never)]
pub fn list(path: &str) -> FsResult<Vec<Entry>> {
    let fs = FS.lock();
    let id = fs.resolve(path)?;
    if fs.nodes[id].kind != Kind::Dir {
        return Err(FsError::NotDir);
    }
    Ok(fs.nodes[id]
        .children
        .iter()
        .map(|&c| &fs.nodes[c])
        .filter(|n| n.kind != Kind::Free)
        .map(|n| Entry {
            name: n.name.clone(),
            kind: n.kind,
            size: n.data.len(),
        })
        .collect())
}

#[inline(never)]
pub fn cd(path: &str) -> FsResult<()> {
    let mut fs = FS.lock();
    let id = fs.resolve(path)?;
    if fs.nodes[id].kind != Kind::Dir {
        return Err(FsError::NotDir);
    }
    fs.cwd = id;
    Ok(())
}

#[inline(never)]
pub fn pwd() -> Vec<u8> {
    FS.lock().pwd()
}

/// (toplam dosya bayti, aktif dugum sayisi, toplam dugum)
#[inline(never)]
pub fn usage() -> (usize, usize, usize) {
    let fs = FS.lock();
    let mut bytes = 0;
    let mut live = 0;
    for n in fs.nodes.iter() {
        if n.kind != Kind::Free {
            live += 1;
            bytes += n.data.len();
        }
    }
    (bytes, live, fs.nodes.len())
}

// ---------------------------------------------------------------------------
// /proc uretecleri (FS kilidi SERBESTken calisir)
// ---------------------------------------------------------------------------

fn gen_mem() -> Vec<u8> {
    let pg = crate::mem::phys::PAGE;
    format!(
        "fiziksel: {} MiB yonetilen, {} MiB bos, {} MiB ayirilmis\n",
        crate::mem::phys::managed_frames() * pg / (1024 * 1024),
        crate::mem::phys::free_frames_count() * pg / (1024 * 1024),
        crate::mem::phys::used_frames_count() * pg / (1024 * 1024),
    )
    .into_bytes()
}

fn gen_uptime() -> Vec<u8> {
    let t = crate::arch::x86_64::pit::ticks();
    format!("{} ms ({} tik)\n", t, t).into_bytes()
}

fn gen_ps() -> Vec<u8> {
    let mut s = format!("{:<4} {:<10} {:<8}\n", "id", "ad", "durum");
    for (i, t) in crate::task::task_list().iter().enumerate() {
        if t.state != "free" {
            s.push_str(&format!("{:<4} {:<10} {:<8}\n", i, t.name, t.state));
        }
    }
    s.push_str(&format!("baglam degistirme: {}\n", crate::task::switch_count()));
    s.into_bytes()
}

fn gen_cmdline() -> Vec<u8> {
    let mut v = FS.lock().cmdline.clone();
    v.push(b'\n');
    v
}

fn gen_proc_motd() -> Vec<u8> {
    format!("crabOS v0.1 - calisan cekirdek, canli /proc (okudugun da bu satir)\n").into_bytes()
}
