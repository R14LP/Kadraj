use super::{H, W};
use std::{
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Performance::*},
};
const SIZE: usize = W * H * 3 / 2;
const SLOT: usize = SIZE + 32;
const HEADER: usize = 96;
pub struct CameraOut {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    index: u32,
}
impl CameraOut {
    pub fn open() -> Option<Self> {
        let name: Vec<_> = "OBSVirtualCamVideo\0".encode_utf16().collect();
        // Only initialize a new mapping. The three NV12 slots are 32-byte aligned.
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE,
                0,
                (HEADER + 3 * SLOT) as u32,
                name.as_ptr(),
            );
            if handle.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, HEADER + 3 * SLOT);
            if view.Value.is_null() {
                CloseHandle(handle);
                return None;
            }
            let p = view.Value.cast::<u32>();
            for i in 0..3 {
                p.add(i + 3).write((HEADER + i * SLOT) as u32);
            }
            p.add(7).write(W as u32);
            p.add(8).write(H as u32);
            p.add(10).cast::<u64>().write(333333);
            AtomicU32::from_ptr(p.add(2)).store(1, Ordering::Release);
            Some(Self {
                handle,
                view,
                index: 0,
            })
        }
    }
    pub fn write(&mut self, data: &[u8]) {
        assert_eq!(data.len(), SIZE);
        self.index = self.index.wrapping_add(1);
        unsafe {
            let p = self.view.Value.cast::<u32>();
            let slot = self
                .view
                .Value
                .cast::<u8>()
                .add(HEADER + SLOT * (self.index % 3) as usize);
            let mut t = 0;
            let mut hz = 0;
            QueryPerformanceCounter(&mut t);
            QueryPerformanceFrequency(&mut hz);
            AtomicU32::from_ptr(p).store(self.index, Ordering::SeqCst);
            slot.cast::<u64>()
                .write((t as i128 * 10_000_000 / hz as i128) as u64);
            ptr::copy_nonoverlapping(data.as_ptr(), slot.add(32), SIZE);
            AtomicU32::from_ptr(p.add(1)).store(self.index, Ordering::Release);
            AtomicU32::from_ptr(p.add(2)).store(2, Ordering::Release);
        }
    }
}
impl Drop for CameraOut {
    fn drop(&mut self) {
        unsafe {
            AtomicU32::from_ptr(self.view.Value.cast::<u32>().add(2)).store(3, Ordering::Release);
            UnmapViewOfFile(self.view);
            CloseHandle(self.handle);
        }
    }
}
