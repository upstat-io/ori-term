//! What only the loader needed of the program, given back once it is through.

use libc::{PF_W, PT_DYNAMIC, PT_LOAD, dl_phdr_info};
use std::ffi::{c_int, c_void};
use std::ops::Range;

/// The names and values of the dynamic section are words of this size, as `ld.so` reads them.
type Entry = [usize; 2];
const END: usize = 0;
const RELA: usize = 7;
const RELA_SIZE: usize = 8;
const WRITES_CODE: usize = 22;
const CALLS: usize = 23;

/// Gives back the table of addresses that the loader wrote at the start: 1.1 MB in each process,
/// read once before `main` and never again.
pub fn give_back() {
    let Some(pages) = pages() else { return };
    // SAFETY: the pages are of the program's file and nobody can write to them, so they are as
    // they are in the file. Whoever reads them again has them from there, with the same in them.
    unsafe { libc::madvise(pages.start as *mut c_void, pages.len(), libc::MADV_DONTNEED) };
}

/// The whole pages of that table, if all of it is as expected.
fn pages() -> Option<Range<usize>> {
    unsafe extern "C" fn first(program: *mut dl_phdr_info, _: usize, found: *mut c_void) -> c_int {
        // SAFETY: the loader hands out what lives for this call, and `found` is that of below.
        // The dynamic section is mapped for as long as the program runs, and has its end in it.
        unsafe {
            let base = (*program).dlpi_addr as usize;
            let mut loaded = Vec::new();
            let mut entries = Vec::new();
            for n in 0..(*program).dlpi_phnum as usize {
                let part = &*(*program).dlpi_phdr.add(n);
                let start = base.wrapping_add(part.p_vaddr as usize);
                match part.p_type {
                    PT_LOAD => loaded.push((start..start.saturating_add(part.p_filesz as usize), part.p_flags & PF_W != 0)),
                    PT_DYNAMIC => {
                        let most = part.p_memsz as usize / size_of::<Entry>();
                        entries.extend((0..most).map(|n| *(start as *const Entry).add(n)).take_while(|e| e[0] != END));
                    }
                    _ => {}
                }
            }
            let page = usize::try_from(libc::sysconf(libc::_SC_PAGESIZE)).unwrap_or(0);
            *found.cast::<Option<Range<usize>>>() = inside(base, &loaded, &entries, page);
        }
        // The first is the program itself, and no other is wanted.
        1
    }
    let mut found: Option<Range<usize>> = None;
    // SAFETY: `first` takes what this hands it, and is done with it when this returns.
    unsafe { libc::dl_iterate_phdr(Some(first), (&raw mut found).cast()) };
    found
}

/// The whole pages of the table within what is `loaded`, each part with whether it can be written.
fn inside(base: usize, loaded: &[(Range<usize>, bool)], entries: &[Entry], page: usize) -> Option<Range<usize>> {
    let of = |name| entries.iter().find(|e| e[0] == name).map(|e| e[1]);
    // Some loaders write the real address over the one in the file.
    let place = |at: usize| if at < base { base.checked_add(at) } else { Some(at) };
    if !page.is_power_of_two() || of(WRITES_CODE).is_some() {
        return None;
    }
    let start = place(of(RELA)?)?;
    let mut end = start.checked_add(of(RELA_SIZE)?)?;
    // Functions of libraries may be looked up at their first call, from a table that can be the
    // end of this one.
    if let Some(calls) = of(CALLS) {
        let calls = place(calls)?;
        if (start..end).contains(&calls) {
            end = calls;
        }
    }
    loaded.iter().find(|(part, writable)| !writable && part.start <= start && end <= part.end)?;
    let pages = start.checked_next_multiple_of(page)?..end & !(page - 1);
    (!pages.is_empty()).then_some(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x5500_0000_0000;
    const PAGE: usize = 4096;

    fn parts() -> Vec<(Range<usize>, bool)> {
        vec![(BASE..BASE + 0x50000, false), (BASE + 0x50000..BASE + 0x60000, true)]
    }

    #[test]
    fn only_whole_pages_inside_the_table_are_given_back() {
        let table = [[RELA, 0x25a0], [RELA_SIZE, 0x4000]];
        let whole = Some(BASE + 0x3000..BASE + 0x6000);
        assert_eq!(inside(BASE, &parts(), &table, PAGE), whole);
        // As it is once the loader has written the real address there.
        assert_eq!(inside(BASE, &parts(), &[[RELA, BASE + 0x25a0], [RELA_SIZE, 0x4000]], PAGE), whole);
        assert_eq!(inside(BASE, &parts(), &table, 0x2000), Some(BASE + 0x4000..BASE + 0x6000));
        // What is looked up later stays, at the end of the table or behind it.
        assert_eq!(inside(BASE, &parts(), &[table[0], table[1], [CALLS, 0x5800]], PAGE), Some(BASE + 0x3000..BASE + 0x5000));
        assert_eq!(inside(BASE, &parts(), &[table[0], table[1], [CALLS, 0x65a0]], PAGE), whole);
    }

    #[test]
    fn nothing_is_given_back_where_anything_is_not_as_expected() {
        let none = |entries: &[Entry], page| assert_eq!(inside(BASE, &parts(), entries, page), None, "{entries:x?}");
        none(&[], PAGE);
        none(&[[RELA, 0x25a0]], PAGE);
        none(&[[RELA_SIZE, 0x4000]], PAGE);
        // Less than a page, a page it can write to, one that reaches there, and one out of all bounds.
        none(&[[RELA, 0x25a0], [RELA_SIZE, 0x900]], PAGE);
        none(&[[RELA, 0x51000], [RELA_SIZE, 0x4000]], PAGE);
        none(&[[RELA, 0x4f000], [RELA_SIZE, 0x4000]], PAGE);
        none(&[[RELA, 0x25a0], [RELA_SIZE, usize::MAX]], PAGE);
        none(&[[RELA, 0x25a0], [RELA_SIZE, 0x4000], [WRITES_CODE, 0]], PAGE);
        none(&[[RELA, 0x25a0], [RELA_SIZE, 0x4000]], 0);
    }

    /// How much of `pages` is in memory for this process, in KB.
    fn resident(pages: &Range<usize>) -> usize {
        let maps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut here = false;
        for line in maps.lines() {
            let first = line.split(' ').next().unwrap();
            if let Some((start, end)) = first.split_once('-') {
                let at = |s| usize::from_str_radix(s, 16).unwrap();
                here = (at(start)..at(end)).contains(&pages.start);
            } else if here && first == "Rss:" {
                return line.split_whitespace().nth(1).unwrap().parse().unwrap();
            }
        }
        panic!("the table is not mapped");
    }

    #[test]
    fn a_program_goes_on_without_it() {
        let pages = pages().expect("this program has such a table");
        // SAFETY: the pages are mapped for reading as long as the program runs.
        let table = unsafe { std::slice::from_raw_parts(pages.start as *const u8, pages.len()) };
        let before = table.to_vec();
        let had = resident(&pages);
        give_back();
        let has = resident(&pages);
        // Other tests read their own constants meanwhile, which are in the same mapping.
        assert!(has + pages.len() / 1024 / 2 < had, "{had} KB before and {has} after, for {pages:x?}");
        // SAFETY: a library that every Linux with this loader has, and a name in it.
        unsafe {
            let library = libc::dlopen(c"libm.so.6".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            assert!(!library.is_null() && !libc::dlsym(library, c"cos".as_ptr()).is_null());
            libc::dlclose(library);
        }
        let fell = std::panic::catch_unwind(|| {
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            std::panic::panic_any(trace);
        });
        let trace = fell.unwrap_err().downcast::<String>().unwrap();
        assert!(trace.contains("a_program_goes_on_without_it"), "{trace}");
        assert!(table == before, "the file has the same in it");
    }
}
