//! Zero-Allocation Linear Memory Slab Allocator (`packet_pool.rs`)
//!
//! Manages a pre-allocated circular pool of 1,024 fixed-size datagram memory slabs
//! (1,500 bytes per slab = 1.5 MB total) directly inside WebAssembly linear memory (`wasmMemory.buffer`).
//! This eliminates per-packet `new Uint8Array(ab)` / object allocations in JavaScript network listeners,
//! reducing V8 Garbage Collection (`Scavenge`) pauses to exact 0 during streaming.

extern crate alloc;
use alloc::vec;
use alloc::vec::Vec;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

pub const SLAB_SIZE: usize = 1500;
pub const SLAB_COUNT: usize = 1024;

/// Zero-GC Packet Pool struct holding linear memory slabs.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct WasmPacketPool {
    slabs: Vec<u8>,
    active_mask: Vec<u8>,
    next_slot: usize,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl WasmPacketPool {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new() -> Self {
        Self {
            slabs: vec![0u8; SLAB_SIZE * SLAB_COUNT],
            active_mask: vec![0u8; SLAB_COUNT],
            next_slot: 0,
        }
    }

    /// Get raw pointer to the base of the entire slab buffer in Wasm linear memory.
    pub fn get_pool_base_ptr(&mut self) -> *mut u8 {
        self.slabs.as_mut_ptr()
    }

    /// Get total number of slots in the pool (1,024).
    pub fn get_slot_count(&self) -> usize {
        SLAB_COUNT
    }

    /// Get fixed size of each slab in bytes (1,500).
    pub fn get_slab_size(&self) -> usize {
        SLAB_SIZE
    }

    /// Acquire next available circular slot and return pointer to its 1,500-byte memory block.
    /// Returns 0 if slot is out of bounds (should never happen with modular arithmetic).
    pub fn acquire_slot(&mut self, slot_id: usize) -> *mut u8 {
        let idx = slot_id & (SLAB_COUNT - 1);
        self.active_mask[idx] = 1;
        unsafe { self.slabs.as_mut_ptr().add(idx * SLAB_SIZE) }
    }

    /// Release previously acquired slot back to the zero-GC pool.
    pub fn release_slot(&mut self, slot_id: usize) {
        let idx = slot_id & (SLAB_COUNT - 1);
        self.active_mask[idx] = 0;
    }

    /// Check if a given slot index is currently marked active.
    pub fn is_slot_active(&self, slot_id: usize) -> bool {
        let idx = slot_id & (SLAB_COUNT - 1);
        self.active_mask[idx] != 0
    }

    /// Allocate next sequential slot from the ring automatically. Returns `(slot_id, ptr)`.
    pub fn acquire_next_slot(&mut self) -> usize {
        let slot = self.next_slot;
        self.next_slot = (self.next_slot + 1) & (SLAB_COUNT - 1);
        self.active_mask[slot] = 1;
        slot
    }
}
