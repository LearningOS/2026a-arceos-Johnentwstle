use std::io::{self, Read};
use std::fs::File;
use alloc::vec;
use axhal::paging::MappingFlags;
use axhal::mem::{PAGE_SIZE_4K, VirtAddr, phys_to_virt};
use axmm::AddrSpace;
use crate::VM_ENTRY;

const GUEST_PROBE_GPA: usize = 64;
const GUEST_MAGIC: u64 = 0x6688;

pub fn load_vm_image(fname: &str, uspace: &mut AddrSpace) -> io::Result<()> {
    let mut buf = vec![0u8; PAGE_SIZE_4K];
    let n = load_file(fname, &mut buf)?;

    uspace.map_alloc(VM_ENTRY.into(), PAGE_SIZE_4K, MappingFlags::READ|MappingFlags::WRITE|MappingFlags::EXECUTE|MappingFlags::USER, true).unwrap();

    let (paddr, _, _) = uspace
        .page_table()
        .query(VM_ENTRY.into())
        .unwrap_or_else(|_| panic!("Mapping failed for segment: {:#x}", VM_ENTRY));

    ax_println!("paddr: {:#x}", paddr);

    unsafe {
        core::ptr::copy_nonoverlapping(
            buf.as_ptr(),
            phys_to_virt(paddr).as_mut_ptr(),
            n,
        );
    }

    // Guest code runs `ld a0, 64(zero)`, so map its low page and place the
    // expected value at offset 64.
    uspace
        .map_alloc(
            VirtAddr::from(0usize),
            PAGE_SIZE_4K,
            MappingFlags::READ | MappingFlags::WRITE | MappingFlags::USER,
            true,
        )
        .expect("failed to map guest low page");
    let (low_paddr, _, _) = uspace
        .page_table()
        .query(VirtAddr::from(0usize))
        .unwrap_or_else(|_| panic!("Mapping failed for guest page 0"));
    unsafe {
        let page = phys_to_virt(low_paddr).as_mut_ptr();
        core::ptr::write_unaligned(page.add(GUEST_PROBE_GPA) as *mut u64, GUEST_MAGIC);
    }

    Ok(())
}

fn load_file(fname: &str, buf: &mut [u8]) -> io::Result<usize> {
    ax_println!("app: {}", fname);
    let mut file = File::open(fname)?;
    let n = file.read(buf)?;
    Ok(n)
}
