//! Preemptive round-robin gorev zamanlayicisi (tek CPU).
//!
//! TEK cerceve bicimi: interrupt (iretq) cercevesi. Gorevler ilk kez de
//! yeniden devam ederken de ayni bicimde durur. Gecis noktasi `int 0x30`
//! (vektor 48): yazili teslim/uyku ve PIT preempt'leri ayna yoldan gecer.
//! Zamanlama degisiklikleri IRQ-KAPALI yapilir (tek CPU'da force_inner guvenli).

use super::arch::x86_64::cpu::{disable_irq, enable_irq, hlt, restore_flags, save_flags, SpinIrqSafe};
use super::arch::x86_64::idt::InterruptFrame;
use super::arch::x86_64::pit;
use alloc::boxed::Box;
use core::arch::{asm, global_asm};

global_asm!(
    r#"
.text
// Gorevin ilk girisi: iret cercevesinden "ret" yerine buraya atlar.
// (Aslinda iretq rip'i dogrudan task_bootstrap'a atlar; biz stub yuzunden
//  rip = task_bootstrap kuruyoruz — asm sadece govdeyi cagirmak icin var.)
.p2align 4
.global task_bootstrap
task_bootstrap:
    call    task_entry_rust
    // govde bitti: CPU'yu birak (int 48 → baska goreve gec)
    int     $48
    cli
1:  hlt
    jmp     1b
"#,
    options(att_syntax)
);

const STACK_SIZE: usize = 16 * 1024;
const MAX_TASKS: usize = 16;
/// Zaman dilimi: 5 PIT tiki = 5 ms
pub const SLICE: u64 = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Free,
    Ready,
    Running,
    Blocked, // wake_at'te uyanir
    Dead,
}

pub struct Task {
    name: &'static str,
    _stack: Option<Box<[u8; STACK_SIZE]>>,
    rsp: usize,
    state: State,
    wake_at: u64,
    id: usize,
}

const FREE_TASK: Task = Task {
    name: "",
    _stack: None,
    rsp: 0,
    state: State::Free,
    wake_at: 0,
    id: 0,
};

struct Sched {
    tasks: [Task; MAX_TASKS],
    current: usize,
    slice_left: u64,
    switches: u64,
    next_id: usize,
}

static SCHED: SpinIrqSafe<Sched> = SpinIrqSafe::new(Sched {
    tasks: [FREE_TASK; MAX_TASKS],
    current: 0,
    slice_left: SLICE,
    switches: 0,
    next_id: 0,
});

static mut TASK_BODIES: [Option<fn()>; MAX_TASKS] = [None; MAX_TASKS];

extern "C" {
    fn task_bootstrap();
}

/// task_bootstrap'tan gelir; CURRENT slotun govdesini calistirir.
#[no_mangle]
extern "C" fn task_entry_rust() {
    let (id, entry) = {
        let s = SCHED.lock();
        (s.tasks[s.current].id, unsafe { TASK_BODIES[s.current] })
    };
    if let Some(f) = entry {
        f();
    }
    SCHED.lock().tasks[id].state = State::Dead;
}

/// Iret cerceveli gorev istegi kur:
/// yigin tepesi (dusuk→yuksek): r15..rax, vec, err, rip, cs, rflags
fn prep_task(s: &mut Sched, id: usize, name: &'static str, body: fn()) {
    let stack = Box::new([0u8; STACK_SIZE]);
    let top = stack.as_ptr() as usize + STACK_SIZE;
    unsafe {
        let base = top - 22 * 8; // 15 GPR + vec + err + rip + cs + rflags + rsp + ss
        let p = base as *mut usize;
        for i in 0..15 {
            core::ptr::write(p.add(i), 0); // r15..rax sahte degerler
        }
        core::ptr::write(p.add(15), 0); // vektor
        core::ptr::write(p.add(16), 0); // hata kodu
        core::ptr::write(p.add(17), task_bootstrap as *const () as usize); // rip
        core::ptr::write(p.add(18), super::arch::x86_64::gdt::KERNEL_CS as usize); // cs
        core::ptr::write(p.add(19), 0x202usize); // rflags: IF=1
        core::ptr::write(p.add(20), top); // rsp (64-bit iret her zaman 5 slot poplar)
        core::ptr::write(p.add(21), super::arch::x86_64::gdt::KERNEL_DS as usize); // ss
        TASK_BODIES[id] = Some(body);
        s.tasks[id] = Task {
            name,
            _stack: Some(stack),
            rsp: base,
            state: State::Ready,
            wake_at: 0,
            id: s.next_id,
        };
        s.next_id += 1;
    }
}

/// idle gorevini kur (hlt dongusu; her zaman hazir).
pub fn init_idle() {
    disable_irq();
    unsafe {
        let s = SCHED.force_inner();
        prep_task(s, 0, "idle", idle_body);
    }
}

fn idle_body() {
    loop {
        hlt();
    }
}

/// Yeni gorev olusturur, slot id doner.
pub fn spawn(name: &'static str, body: fn()) -> usize {
    let mut s = SCHED.lock();
    let id = s
        .tasks
        .iter()
        .position(|t| t.state == State::Free)
        .expect("MAX_TASKS asildi");
    prep_task(&mut s, id, name, body);
    id
}

/// Vektor 48'e yazili giris: CPU zamanlayiciya "beni degistir" der.
#[inline]
fn schedule_int() {
    unsafe { asm!("int 48", options(nomem, preserves_flags)) };
}

/// boot akisindan gorev dunyasina gecis (bir daha donmez).
pub fn enter_tasks(first: usize) -> ! {
    disable_irq();
    unsafe {
        let s = SCHED.force_inner();
        // DIKKAT: gorevleri ASLA Running yapma — Running yalniz gercek current
        // olana verilir; pick_next Running'i atlar ve sahte-Running gorev
        // sonsuz hiz acligina duser (eskiden shell burada kalirdi).
        // Ilk secimi pick_next'in round-robin'i yapar; hepsi Ready kalsin.
        // Boot akisi gorev degildi: boot sirasinda calisan ISR'lar bir gorevi
        // (idle!) Running isaretlemis olabilir — boot baglami terk edildigi icin
        // gercekte HICBIR gorev Running olamaz; hepsi Ready'ye cekilir.
        // (Running-yalneg-gercek-current kurali: aksi halde pick_next atlar
        // ve gorev sonsuza dek hiz acligina duser.)
        for t in s.tasks.iter_mut() {
            if t.state == State::Running {
                t.state = State::Ready;
            }
        }
        s.current = usize::MAX; // gorev-disi (boot) mod bekçisi
        // diag sirasinda ISR boot cercevesini slot0'a yazmis olabilir:
        // idle'in rsp'sini kendi sahte frame'ine sifirla
        if let Some(st) = s.tasks[0]._stack.as_ref() {
            s.tasks[0].rsp = st.as_ptr() as usize + STACK_SIZE - 22 * 8;
        }
        let _ = first;
    }
    loop {
        schedule_int();
    }
}

/// Gorevu bilerek birak.
pub fn yield_now() {
    disable_irq();
    schedule_int();
    // burada gorev yeniden kostrulurken devam edilir; rflags iret ile geldi
}

/// En az `ticks` PIT tiki uyu.
pub fn sleep(ticks: u64) {
    let wake = pit::ticks() + ticks;
    let flags = save_flags();
    disable_irq();
    unsafe {
        let s = SCHED.force_inner();
        let cur = s.current;
        s.tasks[cur].state = State::Blocked;
        s.tasks[cur].wake_at = wake;
    }
    schedule_int();
    // uyanarak donduk; kalan sureyi hlt ile bekle
    while pit::ticks() < wake {
        enable_irq();
        hlt();
        disable_irq();
    }
    restore_flags(flags);
}

fn pick_next(s: &Sched) -> usize {
    let n = pit::ticks();
    for k in 1..=MAX_TASKS {
        let i = (s.current + k) % MAX_TASKS;
        let t = &s.tasks[i];
        match t.state {
            State::Ready => return i,
            State::Blocked if t.wake_at <= n => return i,
            _ => {}
        }
    }
    s.current
}

/// Vektor 48 (yazili gecis) ISR kolu: mevcut gorevi kaydet, sonrakini sec.
pub fn voluntary_switch(frame: *mut InterruptFrame) -> *const u8 {
    let mut s = SCHED.lock();
    do_switch(&mut s, frame);
    s.tasks[s.current].rsp as *const u8
}

/// PIT ISR kolu: tik + preemptive karar.
pub fn timer_tick(frame: *mut InterruptFrame) -> *const u8 {
    pit::tick();
    let mut s = SCHED.lock();
    let now = pit::ticks();
    for t in s.tasks.iter_mut() {
        if t.state == State::Blocked && t.wake_at <= now {
            t.state = State::Ready;
        }
    }
    if s.slice_left > 0 {
        s.slice_left -= 1;
    }
    let preempt = s.slice_left == 0;
    if preempt {
        do_switch(&mut s, frame);
        s.slice_left = SLICE;
        s.tasks[s.current].rsp as *const u8
    } else {
        // degisim yok: ayni cerceveden devam (KRITIK: frame donmeli!)
        frame as *const u8
    }
}

/// Ortak gecis mantigi (kilitli SCHED uzerinden).
fn do_switch(s: &mut Sched, frame: *mut InterruptFrame) {
    let cur = s.current;
    if cur != usize::MAX {
        if s.tasks[cur].state == State::Running {
            s.tasks[cur].state = State::Ready;
        }
        // kesilen baglam HER ZAMAN guncel goreve aittir (Blocked/Ready dahil):
        // uyaninca tam int48 sonrasi devam etmeli — uyku yolunda frame
        // kaydedilmezse gorev sahte ilk frame'den dirilir (cozumleme hatasi!)
        if s.tasks[cur].state != State::Dead {
            s.tasks[cur].rsp = frame as usize;
        }
    }
    let next = pick_next(s);
    if next != cur {
        s.switches += 1;
        s.tasks[next].state = State::Running;
        s.current = next;
    } else if cur != usize::MAX {
        // kimse yok: current devam eder
        s.tasks[cur].rsp = frame as usize;
        if s.tasks[cur].state == State::Ready {
            s.tasks[cur].state = State::Running;
        }
    }
}

pub struct TaskInfo {
    pub name: &'static str,
    pub state: &'static str,
}

pub fn task_list() -> [TaskInfo; MAX_TASKS] {
    let s = SCHED.lock();
    core::array::from_fn(|i| TaskInfo {
        name: s.tasks[i].name,
        state: match s.tasks[i].state {
            State::Free => "free",
            State::Ready => "ready",
            State::Running => "running",
            State::Blocked => "sleep",
            State::Dead => "dead",
        },
    })
}

pub fn switch_count() -> u64 {
    SCHED.lock().switches
}

pub fn current_name() -> &'static str {
    let s = SCHED.lock();
    s.tasks[s.current].name
}
