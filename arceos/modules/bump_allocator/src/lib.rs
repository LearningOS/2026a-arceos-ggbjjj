#![no_std]

use allocator::{AllocError, AllocResult, BaseAllocator, ByteAllocator, PageAllocator};
use core::{alloc::Layout, ptr::NonNull};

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
    start: usize,
    end: usize,
    bytes_end: usize,
    pages_start: usize,
    live_byte_allocations: usize,
}

impl<const SIZE: usize> EarlyAllocator<SIZE> {
    pub const fn new() -> Self {
        Self {
            start: 0,
            end: 0,
            bytes_end: 0,
            pages_start: 0,
            live_byte_allocations: 0,
        }
    }
}

impl<const SIZE: usize> BaseAllocator for EarlyAllocator<SIZE> {
    fn init(&mut self, start: usize, size: usize) {
        assert!(SIZE.is_power_of_two());
        let end = start.checked_add(size).expect("allocator range overflow");
        self.start = start;
        self.end = end;
        self.bytes_end = start;
        self.pages_start = end;
        self.live_byte_allocations = 0;
    }

    fn add_memory(&mut self, start: usize, size: usize) -> AllocResult {
        let end = start.checked_add(size).ok_or(AllocError::InvalidParam)?;
        if size == 0 {
            return Err(AllocError::InvalidParam);
        }
        if self.start == self.end {
            self.init(start, size);
        } else if start < self.end && self.start < end {
            return Err(AllocError::MemoryOverlap);
        } else if start == self.end && self.pages_start == self.end {
            self.end = end;
            self.pages_start = end;
        } else if end == self.start && self.bytes_end == self.start {
            self.start = start;
            self.bytes_end = start;
        } else {
            return Err(AllocError::InvalidParam);
        }
        Ok(())
    }
}

impl<const SIZE: usize> ByteAllocator for EarlyAllocator<SIZE> {
    fn alloc(&mut self, layout: Layout) -> AllocResult<NonNull<u8>> {
        let mask = layout.align() - 1;
        let start = self
            .bytes_end
            .checked_add(mask)
            .ok_or(AllocError::NoMemory)?
            & !mask;
        let end = start
            .checked_add(layout.size().max(1))
            .ok_or(AllocError::NoMemory)?;
        if end > self.pages_start {
            return Err(AllocError::NoMemory);
        }
        let ptr = NonNull::new(start as *mut u8).ok_or(AllocError::InvalidParam)?;
        self.bytes_end = end;
        self.live_byte_allocations += 1;
        Ok(ptr)
    }

    fn dealloc(&mut self, _pos: NonNull<u8>, _layout: Layout) {
        self.live_byte_allocations -= 1;
        if self.live_byte_allocations == 0 {
            self.bytes_end = self.start;
        }
    }

    fn total_bytes(&self) -> usize {
        self.end - self.start
    }

    fn used_bytes(&self) -> usize {
        self.bytes_end - self.start
    }

    fn available_bytes(&self) -> usize {
        self.pages_start - self.bytes_end
    }
}

impl<const SIZE: usize> PageAllocator for EarlyAllocator<SIZE> {
    const PAGE_SIZE: usize = SIZE;

    fn alloc_pages(&mut self, num_pages: usize, align_pow2: usize) -> AllocResult<usize> {
        if num_pages == 0 || !align_pow2.is_power_of_two() {
            return Err(AllocError::InvalidParam);
        }
        let size = num_pages.checked_mul(SIZE).ok_or(AllocError::NoMemory)?;
        let align = align_pow2.max(SIZE);
        let start = self
            .pages_start
            .checked_sub(size)
            .ok_or(AllocError::NoMemory)?
            & !(align - 1);
        if start < self.bytes_end {
            return Err(AllocError::NoMemory);
        }
        self.pages_start = start;
        Ok(start)
    }

    fn dealloc_pages(&mut self, _pos: usize, _num_pages: usize) {}

    fn total_pages(&self) -> usize {
        (self.end / SIZE).saturating_sub(self.start.div_ceil(SIZE))
    }

    fn used_pages(&self) -> usize {
        self.end / SIZE - self.pages_start / SIZE
    }

    fn available_pages(&self) -> usize {
        (self.pages_start / SIZE).saturating_sub(self.bytes_end.div_ceil(SIZE))
    }
}
