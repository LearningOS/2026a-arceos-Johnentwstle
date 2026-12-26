#![no_std]

use core::alloc::Layout;
use core::ptr::NonNull;

use allocator::{AllocError, AllocResult, BaseAllocator, ByteAllocator, PageAllocator};

/// Early memory allocator
/// Use it before formal bytes-allocator and pages-allocator can work!
/// This is a double-end memory range:
/// - Alloc bytes forward
/// - Alloc pages backward
///
/// [ bytes-used | avail-area | pages-used ]
/// |            | -->    <-- |            |
/// start       b_pos        p_pos       end
///
/// For bytes area, 'count' records number of allocations.
/// When it goes down to ZERO, free bytes-used area.
/// For pages area, it will never be freed!
///
pub struct EarlyAllocator<const SIZE: usize> {
    base: usize,
    end: usize,
    byte_pos: usize,
    page_pos: usize,
    byte_alloc_count: usize,
}

impl<const SIZE: usize> EarlyAllocator<SIZE> {
    pub const fn new() -> Self {
        Self {
            base: 0,
            end: 0,
            byte_pos: 0,
            page_pos: 0,
            byte_alloc_count: 0,
        }
    }
}

#[inline]
const fn align_down(pos: usize, align: usize) -> usize {
    pos & !(align - 1)
}

#[inline]
const fn align_up(pos: usize, align: usize) -> usize {
    (pos + align - 1) & !(align - 1)
}

impl<const SIZE: usize> BaseAllocator for EarlyAllocator<SIZE> {
    fn init(&mut self, start: usize, size: usize) {
        self.base = start;
        self.end = start + size;
        self.byte_pos = start;
        self.page_pos = self.end;
        self.byte_alloc_count = 0;
    }

    fn add_memory(&mut self, start: usize, size: usize) -> allocator::AllocResult {
        if size == 0 {
            return Ok(());
        }
        let new_end = start.checked_add(size).ok_or(AllocError::InvalidParam)?;
        if self.base == self.end {
            self.init(start, size);
            return Ok(());
        }
        if start < self.end && self.base < new_end {
            return Err(AllocError::MemoryOverlap);
        }
        if start == self.end {
            self.end = new_end;
            Ok(())
        } else if new_end == self.base {
            self.base = start;
            Ok(())
        } else {
            // A bump allocator can only manage one contiguous range.
            Err(AllocError::InvalidParam)
        }
    }
}

impl<const SIZE: usize> ByteAllocator for EarlyAllocator<SIZE> {
    fn alloc(&mut self, layout: Layout) -> AllocResult<NonNull<u8>> {
        let size = layout.size().max(1);
        let pos = align_up(self.byte_pos, layout.align());
        let new_byte_pos = pos.checked_add(size).ok_or(AllocError::NoMemory)?;
        if new_byte_pos > self.page_pos {
            return Err(AllocError::NoMemory);
        }
        self.byte_pos = new_byte_pos;
        self.byte_alloc_count += 1;
        // `pos` is nonzero since the region is nonempty after `init`.
        Ok(unsafe { NonNull::new_unchecked(pos as *mut u8) })
    }

    fn dealloc(&mut self, _pos: NonNull<u8>, _layout: Layout) {
        debug_assert!(self.byte_alloc_count > 0);
        if self.byte_alloc_count > 0 {
            self.byte_alloc_count -= 1;
            if self.byte_alloc_count == 0 {
                self.byte_pos = self.base;
            }
        }
    }

    fn total_bytes(&self) -> usize {
        self.end - self.base
    }

    fn used_bytes(&self) -> usize {
        self.byte_pos - self.base
    }

    fn available_bytes(&self) -> usize {
        self.page_pos - self.byte_pos
    }
}

impl<const SIZE: usize> PageAllocator for EarlyAllocator<SIZE> {
    const PAGE_SIZE: usize = SIZE;

    fn alloc_pages(
        &mut self,
        num_pages: usize,
        align_pow2: usize,
    ) -> allocator::AllocResult<usize> {
        if num_pages == 0 {
            return Err(AllocError::InvalidParam);
        }
        let size = num_pages
            .checked_mul(SIZE)
            .ok_or(AllocError::InvalidParam)?;
        let align = 1usize
            .checked_shl(align_pow2 as u32)
            .ok_or(AllocError::InvalidParam)?;
        let new_page_pos = align_down(
            self.page_pos.checked_sub(size).ok_or(AllocError::NoMemory)?,
            align,
        );
        if new_page_pos < self.byte_pos {
            return Err(AllocError::NoMemory);
        }
        self.page_pos = new_page_pos;
        Ok(new_page_pos)
    }

    fn dealloc_pages(&mut self, _pos: usize, _num_pages: usize) {
        // Pages are never freed in the early allocator.
    }

    fn total_pages(&self) -> usize {
        (self.end - self.base) / SIZE
    }

    fn used_pages(&self) -> usize {
        (self.end - self.page_pos) / SIZE
    }

    fn available_pages(&self) -> usize {
        (self.page_pos - self.byte_pos) / SIZE
    }
}
