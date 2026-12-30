# crabOS

A minimal **x86_64 operating system kernel written in pure Rust** — `no_std`, **zero external
crates** (only `core`/`alloc`). It boots as a **Multiboot v1** ELF directly via QEMU's
`-kernel` flag (no bootloader image needed) and brings up its own paging, GDT/TSS, IDT/PIC,
timer, heap, preemptive scheduler, text console and shell.

Source comments are in Turkish; this README is in English.

## Features

- **Boot**: Multiboot v1 header + 32→64-bit long-mode trampoline written with
  `core::arch::global_asm!` (AT&T syntax, `options(att_syntax)`); initial page tables using
  2 MiB huge pages, identity-mapped first 1 GiB, `GLOBAL` pages + `CR4.PGE`.
- **CPU**: own 64-bit GDT + TSS (IST1 stack for double-fault/NMI), full IDT (common stub →
  Rust dispatcher that can return a *new* RSP), 8259 PIC remap, 8254 PIT at 1 kHz, MC146818 RTC.
- **Memory**: 4 KiB-granular **bitmap physical frame allocator** (manages < 1 GiB, matching the
  identity map) and a **class-based kernel heap** (power-of-two size classes, splittable
  free-list blocks, 2 MiB arena growth) registered as `GlobalAlloc` — so `Vec`/`Box`/`String` work.
- **Scheduler**: **preemptive round-robin**, single-CPU, single `iretq` frame format for both
  first-run and resume; voluntary yield via `int 0x30` (vector 48) — same path as PIT preemption.
  Tasks with `sleep()` support.
- **Console & shell**: `kprintln!` fan-out to COM1 serial + VGA text mode (dirty-line writes,
  hardware cursor); PS/2 keyboard (scancode set 1) → interactive shell with `help` and friends.
- **RAMFS** (`src/fs/mod.rs`): fully in-memory tree filesystem under one IRQ-safe lock —
  `mkdir/write/read/rm/list/cd/pwd/df` (absolute + relative paths, `.`/`..`), tombstoned node
  arena, and **live `/proc` files** (`mem`, `uptime`, `ps`, `cmdline`, `motd`) generated fresh
  on every read; Multiboot modules (QEMU `-initrd`) auto-mount under `/boot/`.
- **CI self-test**: kernel cmdline `ci` enables headless mode — phase A synchronous tests +
  benchmarks, phase B task/timer tests, then it prints `TUM TESTLER GECTI` and power-offs via
  the `isa-debug-exit` device (QEMU exit code **33**). Panics/exceptions exit **35**.

## Requirements

- **Rust** (stable, recent — tested with 1.100; no `#![feature]` is used) via rustup:
  ```powershell
  rustup target add x86_64-unknown-none
  rustup component add llvm-tools    # rust-lld / LLVM tools (see .cargo/config.toml)
  ```
- **QEMU** system emulator for x86_64. It does **not** need to be on `PATH`; this machine has
  it at `E:\armOS-build\qemu\qemu-system-x86_64w.exe` (the trailing `w` = GUI-subsystem build).
  `run.ps1` takes an explicit path and can be pointed elsewhere with `-Qemu`.
- Windows + PowerShell 5.1+ for `run.ps1` (the kernel itself is host-OS agnostic — any host
  that can run cargo and QEMU works).

## Build / Run / Test

### run.ps1 (recommended)

If script execution is blocked by policy, either run:

```powershell
powershell -ExecutionPolicy Bypass -File .\run.ps1 -Test
```

or unlock the current session only: `Set-ExecutionPolicy -Scope Process Bypass`, then use
`.\run.ps1` directly (`pwsh -File .\run.ps1` works too).

| Command | What it does |
|---|---|
| `.\run.ps1` or `.\run.ps1 -Test` | `cargo build --release`, then headless CI boot in QEMU; waits up to `-TimeoutSec` (default 90 s), verifies exit code **33** *or* the string `TUM TESTLER GECTI` in `qemu_ser.txt`, prints the tail of the serial log. Script exits 0=PASS, 1=FAIL, 2=TIMEOUT. |
| `.\run.ps1 -Run` (or `-Interactive`) | build, then interactive QEMU: VGA window + PS/2 keyboard, serial mirrored to your terminal via `-serial mon:stdio`. Type `help` at the kernel prompt (input goes to the **QEMU window**; `Ctrl-A x` quits QEMU from the terminal). |
| `.\run.ps1 -BuildOnly` | just `cargo build --release`. |
| `-Qemu <path>` | override the hard-coded QEMU binary location. |
| `-Display sdl` / `-Display windows` | force a display backend in interactive mode (default `auto` = omit `-display` and let QEMU choose). |

### Raw commands

```powershell
cargo build --release
# artifact (ELF, so NO .exe suffix even on Windows):
#   target/x86_64-unknown-none/release/crabos
```

Headless CI run (exactly what `-Test` does):

```powershell
Remove-Item qemu_ser.txt -ErrorAction SilentlyContinue
& 'E:\armOS-build\qemu\qemu-system-x86_64w.exe' `
    -kernel target/x86_64-unknown-none/release/crabos `
    -append ci -m 256 -display none -serial file:qemu_ser.txt `
    -device isa-debug-exit,iobase=0x500,iosize=0x04 `
    -no-reboot -cpu max
$LASTEXITCODE   # 33 => all tests passed, 35 => kernel reported failure
```

Interactive run: same but drop `-append ci`, `-display none` and `-serial file:...`,
use `-serial mon:stdio` instead.

**Success criteria**: QEMU exit code `33` (= `(0x10<<1)|1` written to the `isa-debug-exit`
port 0x500) **and/or** the line `TUM TESTLER GECTI` (exact ASCII, from `autotest_task` in
`src/shell.rs`) at the end of the console/serial log.

## Known pitfalls

- **`-cpu max` is required.** The kernel may emit SSE/POPCNT-era instructions; QEMU's default
  CPU model can lack them.
- **Never pass `-no-shutdown`.** It swallows `isa-debug-exit` — the kernel "powers off" but
  QEMU keeps running, so CI hangs until timeout. (`-no-reboot` is fine and is used.)
- **Assembly syntax**: rustc's inline `asm!` defaults to **Intel** syntax, but all
  `global_asm!` blocks in this project are **AT&T** (`options(att_syntax)`). Don't mix the two
  conventions when editing `boot.rs` / `idt.rs` / `task.rs`.
- **PowerShell traps**:
  - cargo writes progress to *stderr*, which PowerShell can wrap as `NativeCommandError`.
    Check `$LASTEXITCODE`, never grep output for the word "error".
  - `qemu-system-x86_64*w.exe` is a GUI-subsystem binary: `& exe` doesn't wait and
    `Start-Process -PassThru` can report an empty `ExitCode`. `run.ps1` uses
    `System.Diagnostics.ProcessStartInfo` with `UseShellExecute=false` +
    `WaitForExit(timeout)`, and double-checks the serial log for the success string regardless.
  - If a stray QEMU survives (e.g. after Ctrl-C): `Stop-Process -Name 'qemu-system-x86_64w' -Force`.
- **No `.exe`**: the `x86_64-unknown-none` target produces a bare ELF; the binary is literally
  named `crabos` even on a Windows host.
- **Static + spin-lock + `&mut` guard: keep ops opaque.** Handing a `&mut Fs` out of a
  `SpinIrqSafe<static>` deref is fine *per lock*, but when the fs ops get **inlined** into the
  same function, LLVM joins their alias scopes and silently misoptimizes whole calls away
  (observed: `mkdir` returning a stale `Exists`, duplicated nodes — a layout-sensitive
  heisenbug). `#[inline(never)]` on the fs public API is the barrier that keeps it correct;
  don't remove it "for optimization". (`core::hint::black_box` on the deref alone was *not*
  enough.)
- **Heap arena chunks must be allocated aligned to their own size** (`alloc_frames_aligned`):
  the buddy split math assumes `addr % block_size == 0`; plain 4 KiB-aligned frames produced
  overlapping blocks (caught by the free-list `audit()` + canary test — keep those).
- **Keyboard scancode table is positional**: PS/2 set-1 has holes (LAlt @ `0x38`, space @
  `0x39`); a missing slot silently shifts every later key (space once typed "nothing", Alt
  typed "space"). Verify by index, not by counting entries.

## File map

```
Cargo.toml                 package + release profile (opt-level 3, LTO, panic=abort)
linker.ld                  custom link script (entry, .multiboot header first, section layout)
.cargo/config.toml         default target x86_64-unknown-none, rust-lld, -T linker.ld, static relocs
run.ps1                    build / headless-CI / interactive runner (this repo's entry point)
qemu_ser.txt               serial console capture produced by the last CI run

src/main.rs                kernel_main: init sequence, CI-mode detection, kernel_interrupt
                           dispatcher (PIT/keyboard/syscall/exceptions), panic handler,
                           qemu_shutdown (isa-debug-exit 0x500)
src/console.rs             kprintln!/kprint! macros: single-lock fan-out to serial + VGA
src/shell.rs               phase-A self-tests + TSC benchmarks, autotest_task (phase B,
                           prints "TUM TESTLER GECTI", triggers CI shutdown), interactive shell
src/task.rs                preemptive round-robin scheduler: TCBs, sleep queues, int 0x30
                           (vec 48) switch path, PIT-driven preemption, bootstrap asm
src/arch/x86_64/boot.rs    Multiboot v1 header, 32->64 long-mode trampoline (global_asm!,
                           AT&T), 2 MiB huge-page identity map, boot stack, multiboot info parse
src/arch/x86_64/cpu.rs     port I/O (inb/outb), rdtsc, hlt/halt_loop, cpuid brand string,
                           IRQ flag save/restore, IRQ-safe spin lock
src/arch/x86_64/gdt.rs     64-bit GDT + TSS with IST1 (double-fault / NMI safety stack)
src/arch/x86_64/idt.rs     IDT (48 vectors, common stub saves all GPRs), PIC remap/EOI,
                           InterruptFrame shared with the scheduler
src/arch/x86_64/keyboard.rs 8042 PS/2 driver, scancode set 1 -> ASCII ring buffer (IRQ1)
src/arch/x86_64/pit.rs     8254 PIT at 1000 Hz, global tick counter
src/arch/x86_64/rtc.rs     MC146818 RTC date/time read (update-in-progress safe)
src/arch/x86_64/serial.rs  COM1 (16550A) driver — primary console for headless CI
src/arch/x86_64/vga.rs     80x25 text mode at 0xB8000, per-line dirty tracking + HW cursor
src/mem/phys.rs            4 KiB bitmap frame allocator (< 1 GiB identity-mapped region),
                           size-aligned runs for the heap's buddy allocator
src/mem/heap.rs            class-based kernel heap (power-of-two, splittable free-list),
                           GlobalAlloc for core's alloc crate, plus audit() consistency checker
src/fs/mod.rs              RAMFS: node-arena tree, path resolution, live /proc generators,
                           multiboot-module mounting; public API is #[inline(never)] (see
                           "Known pitfalls")
```
