//! Host DMA controller: walks GPU linked lists and copies block transfers
//! synchronously (the host GPU is a software rasterizer, so completion is
//! immediate).

use psx_hw::dma as reg;
use psx_hw::dma::linked_list;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Channel {
    MdecIn = 0,
    MdecOut = 1,
    Gpu = 2,
    Cd = 3,
    Spu = 4,
    Expansion = 5,
    OrderingTableClear = 6,
}

impl Channel {
    pub const fn register_base(self) -> u32 {
        reg::CHANNEL_BASE + reg::CHANNEL_STRIDE * (self as u32)
    }
    pub const fn enable_bit(self) -> u32 {
        3 + 4 * (self as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub address: u32,
    pub size: u32,
    pub control: u32,
}

pub const fn size_words(words: u16) -> u32 { words as u32 }
pub const fn size_blocks(block_size: u16, block_count: u16) -> u32 {
    (block_size as u32) | ((block_count as u32) << 16)
}

#[inline(always)]
pub fn compiler_barrier() {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

pub mod raw {
    use super::Channel;
    pub unsafe fn set_address(_ch: Channel, _addr: u32) {}
    pub unsafe fn set_size(_ch: Channel, _value: u32) {}
    pub unsafe fn set_control(_ch: Channel, _value: u32) {}
}

pub fn address(_ch: Channel) -> u32 { 0 }
pub fn control(_ch: Channel) -> u32 { 0 }
pub fn is_busy(_ch: Channel) -> bool { false }
pub fn enable_channel(_ch: Channel) {}
pub fn enable_irq(_ch: Channel) {}
pub fn is_irq_flagged(_ch: Channel) -> bool { false }
pub fn acknowledge_irq(_ch: Channel) -> bool { false }
pub fn abort(_ch: Channel) {}
pub fn wait_done(_ch: Channel, _spins: u32) -> bool { true }
pub fn wait_or_abort(_ch: Channel, _spins: u32) -> bool { true }

pub const DEFAULT_SPINS: u32 = 500_000;
pub const SPU_CLOCKS_PER_WORD: u32 = 66;
const MIN_CLOCKS_PER_SPIN: u32 = 8;
const SPU_WAIT_MARGIN: u32 = 16;
const SPU_WAIT_BASE_SPINS: u32 = 2_048;
pub const fn spu_wait_spins(words: u32) -> u32 {
    let per_word = SPU_CLOCKS_PER_WORD * SPU_WAIT_MARGIN / MIN_CLOCKS_PER_SPIN;
    SPU_WAIT_BASE_SPINS.saturating_add(words.saturating_mul(per_word))
}

pub unsafe fn start(ch: Channel, transfer: Transfer) {
    match ch {
        Channel::Gpu => {
            let sync = transfer.control & (3 << 9);
            if sync == reg::CHCR_SYNC_LINKED {
                walk_linked_list(transfer.address);
            } else if sync == reg::CHCR_SYNC_BLOCK {
                let block_words = (transfer.size & 0xffff) as usize;
                let blocks = ((transfer.size >> 16) & 0xffff).max(1) as usize;
                let src = whole(transfer.address);
                if transfer.address != 0 {
                    for i in 0..block_words * blocks {
                        let word = core::ptr::read_unaligned(src.add(i));
                        crate::gpu::push_gp0(word);
                    }
                }
            } else {
                // Manual GPU transfer
                let words = (transfer.size & 0xffff) as usize;
                let src = whole(transfer.address);
                if transfer.address != 0 {
                    for i in 0..words {
                        let word = core::ptr::read_unaligned(src.add(i));
                        crate::gpu::push_gp0(word);
                    }
                }
            }
        }
        Channel::Spu => {
            let block_words = (transfer.size & 0xffff) as usize;
            let blocks = ((transfer.size >> 16) & 0xffff).max(1) as usize;
            let src = whole(transfer.address);
            if transfer.address != 0 {
                let mut words = Vec::with_capacity(block_words * blocks);
                for i in 0..block_words * blocks {
                    words.push(core::ptr::read_unaligned(src.add(i)));
                }
                crate::host_spu::dma_write_words(&words);
            }
        }
        Channel::OrderingTableClear => {
            let last = whole(transfer.address) as *mut u32;
            let words = (transfer.size & 0xffff) as usize;
            if transfer.address != 0 {
                unsafe {
                    *last = linked_list::END;
                    for i in 1..words {
                        let prev = last.sub(i);
                        let next_addr = (prev.add(1) as usize as u32) & linked_list::ADDRESS_MASK;
                        *prev = next_addr;
                    }
                }
            }
        }
        _ => {}
    }
}

pub unsafe fn start_unguarded(ch: Channel, transfer: Transfer) {
    unsafe { start(ch, transfer) }
}

/// Where the program or library this code is part of was loaded. Everything DMA
/// reads is a static of the game's, so it lies in the 16 MB from here, and an
/// address of which only the low bits were kept can be made whole.
fn image() -> usize {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::{c_char, c_int, c_void};
        #[repr(C)]
        struct Info {
            file: *const c_char,
            base: *mut c_void,
            name: *const c_char,
            at: *mut c_void,
        }
        extern "C" {
            fn dladdr(at: *const c_void, info: *mut Info) -> c_int;
        }
        static BASE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *BASE.get_or_init(|| unsafe {
            let mut info: Info = core::mem::zeroed();
            if dladdr(&raw const BASE as *const c_void, &mut info) == 0 { 0 } else { info.base as usize }
        })
    }
    #[cfg(not(target_os = "linux"))]
    0
}

/// The whole of a 32-bit address.
fn whole(address: u32) -> *const u32 {
    let base = image();
    (base + address.wrapping_sub(base as u32) as usize) as *const u32
}

/// The whole of an ordering table's 24-bit one.
fn linked(low: u32) -> *const u32 {
    let base = image();
    (base + (low.wrapping_sub(base as u32) & linked_list::ADDRESS_MASK) as usize) as *const u32
}

fn walk_linked_list(address: u32) {
    if address == 0 {
        return;
    }
    let mut node = whole(address);
    // Bound the walk so a corrupt/list pointer can never hang the host.
    let mut guard = 0usize;
    loop {
        guard += 1;
        if guard > 1_000_000 {
            eprintln!("psx-io: DMA linked-list walk exceeded bound at {node:p}");
            break;
        }
        let tag = unsafe { *node };
        let words = (tag >> 24) as usize;
        let next = tag & linked_list::ADDRESS_MASK;
        if words > 0 {
            voxide_pgxp::drawing(node as usize);
        }
        for i in 1..=words {
            let word = unsafe { *node.add(i) };
            crate::gpu::push_gp0(word);
        }
        if next == linked_list::END || tag == 0 {
            break;
        }
        node = linked(next);
    }
    voxide_pgxp::drawing(0);
}
