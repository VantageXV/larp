//! Calls into the title's script programs: a function at a byte offset of a
//! loaded program, run on the script thread that is running (the one inside
//! the command call the menu works in), as modpapi's scripthook-vi
//! (GPL-3.0-or-later) calls them: the title's `script_call` with the
//! thread, a reference `{offset, program}`, the argument cells and room for
//! the returned cells.
//!
//! `script_call` pushes a frame on the thread, runs the function to its
//! return and leaves the thread "returned" (state 2). The script the menu
//! runs in is in the middle of a command call: back in its loop, the title
//! stops running a thread that is not "running" (state 1) after a command
//! returns. So the state is put back as it was after each call, and a call
//! that does not come back "returned" puts back the thread's frame, stack
//! and depth as they were and is reported as failed.
//!
//! A function's statics are found through the thread's root program: the
//! title's VM looks the function's program up in the root program's
//! imports and adds that import's offset to the thread's statics. So a
//! function is only called on a thread whose root program imports its
//! program (or is it).

use super::game::{TLS_SCRIPT, base, peek, plausible, read};

/// `script_call(thread, &reference, argc, args, ret, retc)`.
const SCRIPT_CALL: usize = 0x03DE_1F10;
/// Its first bytes: `push r15 / r14 / r12 / rsi / rdi / rbp / rbx; sub rsp, 30h`.
const SCRIPT_CALL_ENTRY: [u8; 14] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x30];
/// In a program: its name hash, its version (111) and its code.
const PROGRAM_NAME: usize = 0x10;
const PROGRAM_VERSION: usize = 0x18;
const VERSION: u16 = 0x6F;
const PROGRAM_CODE: usize = 0xE8;
/// In a program: its types (a count and records of 136 bytes, each naming
/// the program it belongs to) and its imports (a count and entries of 24
/// bytes: the program, its name hash and its statics' offset; the first
/// entry is the program itself, the others sorted by name hash).
const TYPE_COUNT: usize = 0x2C;
const TYPES: usize = 0x30;
const TYPE_SIZE: usize = 136;
const TYPE_OWNER: usize = 0x50;
const IMPORT_COUNT: usize = 0x144;
const IMPORTS: usize = 0x148;
const IMPORT_SIZE: usize = 24;
const IMPORT_NAME: usize = 0x08;
const IMPORT_STATICS: usize = 0x0C;
/// The most imports looked through (the VM indexes them with a byte).
const MOST_IMPORTS: usize = 256;
/// In a script thread: its statics and its root program.
const STATICS: usize = 0x18;
const ROOT: usize = 0x20;
/// In a script thread: state (1 running, 2 returned), frame, entry frame,
/// end of the frames, call depth, locals and stack top.
const STATE: usize = 0x10;
const RUNNING: u8 = 1;
const RETURNED: u8 = 2;
const FRAME: usize = 0x48;
const ENTRY_FRAME: usize = 0x50;
const FRAMES_END: usize = 0x58;
const DEPTH: usize = 0x60;
const LOCALS: usize = 0x70;
const STACK_TOP: usize = 0x90;
/// A frame's size, and the frames a call must leave room for.
const FRAME_SIZE: usize = 0x38;
const FRAMES_FREE: usize = 16;
/// The most cells passed or returned (scripthook-vi's limit).
const MOST_CELLS: usize = 64;

/// Why a call was not made, or went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failed {
    /// No script is running on this thread, or it is not running now.
    NoThread,
    /// The program (its name hash) is not loaded (or not the one
    /// expected), or the running script does not import it.
    NoProgram(u32),
    /// The thread has no room for another frame.
    NoRoom,
    /// The function did not come back "returned": the thread was put back.
    Unfinished,
}

/// Whether `script_call` is as expected (checked once, at install).
///
/// # Safety
/// `base` is the title's image.
pub(super) unsafe fn usable(base: usize) -> bool {
    // SAFETY: the image's code, readable.
    let entry = unsafe { std::slice::from_raw_parts((base + SCRIPT_CALL) as *const u8, SCRIPT_CALL_ENTRY.len()) };
    entry == SCRIPT_CALL_ENTRY
}

#[repr(C)]
struct Reference {
    offset: u32,
    pad: u32,
    program: usize,
}

/// The script thread running on this OS thread (`block` its TLS block of
/// the title's), if any.
///
/// # Safety
/// `block` is the calling OS thread's TLS block of the title's.
pub(super) unsafe fn running(block: usize) -> Option<usize> {
    // SAFETY: the block's script field, read as the title reads it.
    unsafe { read::<usize>(block + TLS_SCRIPT) }.filter(|&t| plausible(t))
}

/// The root program of script thread `thread`: the script it runs.
///
/// # Safety
/// `thread` is a live script thread (the one running on this OS thread).
pub(super) unsafe fn root(thread: usize) -> Option<usize> {
    // SAFETY: the thread's field, read as the title's VM reads it.
    unsafe { read::<usize>(thread + ROOT) }.filter(|&p| plausible(p))
}

/// The name hash of the script `thread` runs.
///
/// # Safety
/// As [`root`].
pub(super) unsafe fn root_name(thread: usize) -> Option<u32> {
    // SAFETY: the caller's contract; the program lives while its thread runs.
    unsafe { read::<u32>(root(thread)? + PROGRAM_NAME) }
}

/// The import entry of program `name` in program `program` (the first
/// entry if it is `program` itself).
fn import(program: usize, name: u32) -> Option<usize> {
    let count = (peek::<u32>(program + IMPORT_COUNT)? as usize).min(MOST_IMPORTS);
    let imports = peek::<usize>(program + IMPORTS).filter(|&i| plausible(i))?;
    if count == 0 {
        return None;
    }
    if peek::<u32>(program + PROGRAM_NAME)? == name {
        return Some(imports);
    }
    (1..count).map(|i| imports + i * IMPORT_SIZE).find(|&entry| peek::<u32>(entry + IMPORT_NAME) == Some(name))
}

/// Program `name` as the script `thread` runs links it, if it does (it is
/// that program or imports it): the program its root program's import
/// holds, checked to be a program of that name and version, with code.
///
/// # Safety
/// As [`root`].
unsafe fn linked(thread: usize, name: u32) -> Option<usize> {
    // SAFETY: forwarded.
    let entry = import(unsafe { root(thread) }?, name)?;
    let program = peek::<usize>(entry).filter(|&p| plausible(p))?;
    let ok = peek::<u32>(program + PROGRAM_NAME) == Some(name)
        && peek::<u16>(program + PROGRAM_VERSION) == Some(VERSION)
        && peek::<usize>(program + PROGRAM_CODE).is_some_and(plausible);
    ok.then_some(program)
}

/// The address of `field` (a byte offset) in program `name`'s statics on
/// script thread `thread`, as the title's VM finds it: the thread's statics
/// plus the offset its root program's import gives.
///
/// # Safety
/// As [`root`].
pub(super) unsafe fn static_address(thread: usize, name: u32, field: usize) -> Option<usize> {
    let statics = peek::<usize>(thread + STATICS).filter(|&s| plausible(s))?;
    // SAFETY: forwarded.
    let entry = import(unsafe { root(thread) }?, name)?;
    let offset = peek::<u32>(entry + IMPORT_STATICS)?;
    Some(statics + offset as usize + field)
}

/// Whether `object` is a script object of type `index` of program `name`:
/// its first field is that type's record (ScriptHook VI's `IsStoryObject`).
pub(super) fn is_object(object: usize, name: u32, index: u32) -> bool {
    let check = || -> Option<bool> {
        let kind = peek::<usize>(object).filter(|&k| plausible(k))?;
        let owner = peek::<usize>(kind + TYPE_OWNER).filter(|&o| plausible(o))?;
        if peek::<u32>(owner + PROGRAM_NAME)? != name || peek::<u32>(owner + TYPE_COUNT)? <= index {
            return Some(false);
        }
        let types = peek::<usize>(owner + TYPES)?;
        Some(kind == types + index as usize * TYPE_SIZE)
    };
    check().unwrap_or(false)
}

/// The thread fields a call changes, to put back if it goes wrong.
#[derive(Debug, Clone, Copy)]
struct Kept {
    frame: usize,
    entry: usize,
    depth: u32,
    locals: usize,
    top: usize,
}

/// Runs the function at `offset` of program `program` (its name hash) on
/// the script thread running, with `args`; `ret` gets the cells it returns.
/// The running script must import `program` (its statics are found so).
///
/// # Safety
/// `block` is the calling OS thread's TLS block of the title's; called
/// inside a command call of the script running on it (the menu's visit),
/// with arguments the function takes (pointers to cells that live through
/// the call).
pub(super) unsafe fn call(block: usize, program: u32, offset: u32, args: &[u64], ret: &mut [u64]) -> Result<(), Failed> {
    assert!(args.len() <= MOST_CELLS && ret.len() <= MOST_CELLS, "too many cells");
    // SAFETY: (all below) the thread and program as the title keeps them,
    // the call as scripthook-vi makes it.
    unsafe {
        let thread = running(block).ok_or(Failed::NoThread)?;
        let state = read::<u8>(thread + STATE).ok_or(Failed::NoThread)?;
        if state != RUNNING {
            return Err(Failed::NoThread);
        }
        let at = linked(thread, program).ok_or(Failed::NoProgram(program))?;
        let kept = Kept {
            frame: read::<usize>(thread + FRAME).ok_or(Failed::NoThread)?,
            entry: read::<usize>(thread + ENTRY_FRAME).ok_or(Failed::NoThread)?,
            depth: read::<u32>(thread + DEPTH).ok_or(Failed::NoThread)?,
            locals: read::<usize>(thread + LOCALS).ok_or(Failed::NoThread)?,
            top: read::<usize>(thread + STACK_TOP).ok_or(Failed::NoThread)?,
        };
        let end = read::<usize>(thread + FRAMES_END).ok_or(Failed::NoThread)?;
        if !plausible(kept.frame) || kept.frame + FRAME_SIZE * FRAMES_FREE >= end || !plausible(kept.top) {
            return Err(Failed::NoRoom);
        }
        let reference = Reference { offset, pad: 0, program: at };
        let mut spare = [0u64; 1];
        let (ret_at, retc) = if ret.is_empty() { (spare.as_mut_ptr(), 0) } else { (ret.as_mut_ptr(), ret.len() as u32) };
        let script_call: unsafe extern "C" fn(usize, *const Reference, u32, *const u64, *mut u64, u32) =
            std::mem::transmute(base() + SCRIPT_CALL);
        script_call(thread, &reference, args.len() as u32, args.as_ptr(), ret_at, retc);
        let after = read::<u8>(thread + STATE);
        // Running again, as before the call: the script whose command call
        // this is goes on.
        ((thread + STATE) as *mut u8).write_volatile(state);
        if after == Some(RETURNED) {
            return Ok(());
        }
        tracing::error!(
            program = format_args!("{program:#010x}"),
            offset = format_args!("{offset:#x}"),
            ?after,
            "story menu: a script function did not return; its thread is put back"
        );
        ((thread + FRAME) as *mut usize).write_volatile(kept.frame);
        ((thread + ENTRY_FRAME) as *mut usize).write_volatile(kept.entry);
        ((thread + DEPTH) as *mut u32).write_volatile(kept.depth);
        ((thread + LOCALS) as *mut usize).write_volatile(kept.locals);
        ((thread + STACK_TOP) as *mut usize).write_volatile(kept.top);
        Err(Failed::Unfinished)
    }
}

/// Title structures laid out as the VM reads them, in memory of the test's.
#[cfg(test)]
pub(super) mod fake {
    use super::*;

    /// Zeroed, 8-aligned memory of `bytes` bytes, kept alive by the caller.
    pub(in super::super) fn block(bytes: usize) -> Vec<u64> {
        vec![0; bytes.div_ceil(8)]
    }

    pub(in super::super) fn at(b: &[u64]) -> usize {
        b.as_ptr() as usize
    }

    /// Writes `v` at byte `offset` of `b`.
    pub(in super::super) fn put<T: Copy>(b: &mut [u64], offset: usize, v: T) {
        assert!(offset + size_of::<T>() <= b.len() * 8);
        // SAFETY: inside `b`, checked above.
        unsafe { (b.as_mut_ptr().cast::<u8>().add(offset) as *mut T).write_unaligned(v) };
    }

    /// A program named `name` (version 111, with code) with `types` type
    /// records (each naming the program) and imports `(name, statics
    /// offset)`, the first itself; the others hold no program until linked.
    pub(in super::super) struct Program {
        pub(in super::super) program: Vec<u64>,
        pub(in super::super) types: Vec<u64>,
        pub(in super::super) imports: Vec<u64>,
    }

    impl Program {
        pub(in super::super) fn new(name: u32, types: u32, imports: &[(u32, u32)]) -> Program {
            let mut p = Program {
                program: block(0x200),
                types: block(types as usize * TYPE_SIZE),
                imports: block(imports.len().max(1) * IMPORT_SIZE),
            };
            let program = at(&p.program);
            put(&mut p.program, PROGRAM_NAME, name);
            put(&mut p.program, PROGRAM_VERSION, VERSION);
            put(&mut p.program, PROGRAM_CODE, program);
            put(&mut p.program, TYPE_COUNT, types);
            put(&mut p.program, TYPES, at(&p.types));
            put(&mut p.program, IMPORT_COUNT, imports.len() as u32);
            put(&mut p.program, IMPORTS, at(&p.imports));
            for i in 0..types as usize {
                put(&mut p.types, i * TYPE_SIZE + TYPE_OWNER, program);
            }
            for (i, &(name, statics)) in imports.iter().enumerate() {
                put(&mut p.imports, i * IMPORT_SIZE + IMPORT_NAME, name);
                put(&mut p.imports, i * IMPORT_SIZE + IMPORT_STATICS, statics);
            }
            if !imports.is_empty() {
                put(&mut p.imports, 0, program);
            }
            p
        }

        /// The address of type record `index`.
        pub(in super::super) fn record(&self, index: u32) -> usize {
            at(&self.types) + index as usize * TYPE_SIZE
        }

        /// Import `index` made to hold `other`.
        pub(in super::super) fn link(&mut self, index: usize, other: &Program) {
            put(&mut self.imports, index * IMPORT_SIZE, at(&other.program));
        }
    }

    /// A script thread running `root`, with `statics`.
    pub(in super::super) fn thread(root: &Program, statics: &[u64]) -> Vec<u64> {
        let mut t = block(0x100);
        put(&mut t, STATICS, at(statics));
        put(&mut t, ROOT, at(&root.program));
        t
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn statics_and_programs_are_found_through_the_root_programs_imports() {
        let service = Program::new(0x0E8E_47D1, 0, &[(0x0E8E_47D1, 0)]);
        let mut root = Program::new(0x5B5E_EFFE, 0, &[(0x5B5E_EFFE, 0), (0x08D1_7348, 0x40), (0x0E8E_47D1, 0x100)]);
        root.link(2, &service);
        let statics = block(0x1000);
        let thread = thread(&root, &statics);
        let t = at(&thread);
        // SAFETY: (all below) the fake thread lives through the test.
        unsafe {
            assert_eq!(root_name(t), Some(0x5B5E_EFFE));
            assert_eq!(static_address(t, 0x0E8E_47D1, 8), Some(at(&statics) + 0x108));
            assert_eq!(static_address(t, 0x08D1_7348, 0x4868), Some(at(&statics) + 0x40 + 0x4868));
            assert_eq!(static_address(t, 0xB6CB_0CEB, 0), None, "not imported");
            assert_eq!(linked(t, 0x0E8E_47D1), Some(at(&service.program)));
            assert_eq!(linked(t, 0x5B5E_EFFE), Some(at(&root.program)), "the script itself");
            assert_eq!(linked(t, 0x08D1_7348), None, "an import holding no program");
            assert_eq!(linked(t, 0xB6CB_0CEB), None, "not imported");
        }
        let mut other = Program::new(0x1111_1111, 0, &[(0x1111_1111, 0)]);
        put(&mut other.program, PROGRAM_VERSION, 0x6Eu16);
        let mut root = Program::new(0x5B5E_EFFE, 0, &[(0x5B5E_EFFE, 0), (0x0E8E_47D1, 0x100)]);
        root.link(1, &other);
        let thread2 = fake::thread(&root, &statics);
        // SAFETY: as above.
        assert_eq!(unsafe { linked(at(&thread2), 0x0E8E_47D1) }, None, "another program, another version");
    }

    #[test]
    fn an_object_is_known_by_its_type_record() {
        let program = Program::new(0x0E8E_47D1, 0x4D2, &[]);
        let mut object = block(0x40);
        put(&mut object, 0, program.record(0x4D1));
        let o = at(&object);
        assert!(is_object(o, 0x0E8E_47D1, 0x4D1));
        assert!(!is_object(o, 0x0E8E_47D1, 0x4D0), "another type of the program");
        assert!(!is_object(o, 0xC360_7FD5, 0x4D1), "another program");
        assert!(!is_object(o, 0x0E8E_47D1, 0x4D2), "past the program's types");
        assert!(!is_object(0, 0x0E8E_47D1, 0x4D1));
        put(&mut object, 0, 0x10usize);
        assert!(!is_object(o, 0x0E8E_47D1, 0x4D1), "a type pointer that is not one");
    }

    #[test]
    fn unreadable_memory_is_reported_not_faulted_on() {
        // A reserved page, never committed: reading it would fault.
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
        // SAFETY: a fresh reservation, released below.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert_ne!(page, 0);
        assert_eq!(peek::<u64>(page), None);
        assert!(!is_object(page, 0x0E8E_47D1, 0));
        // SAFETY: the reservation made above.
        unsafe { VirtualFree(page as *mut _, 0, MEM_RELEASE) };
    }
}
