//! B269: the pixels of a [`crate::Framebuffer`]: a whole frame it owns, or a window onto some
//! rows of one, lent to a composite worker. Either way they are addressed with **whole-frame**
//! pixel numbers (`y * w + x`), so the drawing code is the same on both; a window subtracts its
//! first pixel's number and bounds-checks the rest, so a write outside its rows panics
//! (and never reaches another worker's pixels).

use crate::palette::Color;
use std::ops::{Index, IndexMut, Range};

enum Store {
    Own(Vec<Color>),
    /// A window: `ptr..ptr+len` came from a `&mut [Color]` that its creator keeps borrowed for
    /// as long as the window lives (see [`PxBuf::window`]).
    Window,
}

pub(crate) struct PxBuf {
    /// First pixel and how many. For `Own` they point at the Vec's pixels, which are never
    /// grown or moved after construction.
    ptr: *mut Color,
    len: usize,
    /// Whole-frame number of the first pixel.
    base: usize,
    store: Store,
}

// SAFETY: a `PxBuf` is the only handle to its pixels: `Own` owns them, `Window` holds an exclusive borrow.
// `&PxBuf` only reads. So it is Send and Sync exactly as `Vec<Color>` / `&mut [Color]` are.
unsafe impl Send for PxBuf {}
unsafe impl Sync for PxBuf {}

impl PxBuf {
    pub fn own(mut v: Vec<Color>) -> Self {
        Self { ptr: v.as_mut_ptr(), len: v.len(), base: 0, store: Store::Own(v) }
    }

    /// # Safety
    /// `px` must stay exclusively borrowed by the caller for as long as the window exists.
    pub unsafe fn window(px: &mut [Color], base: usize) -> Self {
        Self { ptr: px.as_mut_ptr(), len: px.len(), base, store: Store::Window }
    }

    pub fn is_window(&self) -> bool {
        matches!(self.store, Store::Window)
    }

    pub fn base(&self) -> usize {
        self.base
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn capacity(&self) -> usize {
        match &self.store {
            Store::Own(v) => v.capacity(),
            Store::Window => 0,
        }
    }

    #[inline]
    pub fn all(&self) -> &[Color] {
        // SAFETY: `ptr..ptr+len` is valid and only reachable through `self` (see the struct).
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline]
    pub fn all_mut(&mut self) -> &mut [Color] {
        // SAFETY: as `all`, and `&mut self` makes it exclusive.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    #[inline]
    pub fn get(&self, i: usize) -> Option<&Color> {
        self.all().get(i.wrapping_sub(self.base))
    }
}

impl Clone for PxBuf {
    /// A copy owns its pixels. (A window is never cloned: it would be a whole frame missing rows.)
    fn clone(&self) -> Self {
        assert!(!self.is_window(), "a composite window cannot be cloned");
        Self::own(self.all().to_vec())
    }
}

impl Index<usize> for PxBuf {
    type Output = Color;
    #[inline]
    fn index(&self, i: usize) -> &Color {
        &self.all()[i.wrapping_sub(self.base)]
    }
}

impl IndexMut<usize> for PxBuf {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut Color {
        let b = self.base;
        &mut self.all_mut()[i.wrapping_sub(b)]
    }
}

impl Index<Range<usize>> for PxBuf {
    type Output = [Color];
    #[inline]
    fn index(&self, r: Range<usize>) -> &[Color] {
        &self.all()[r.start.wrapping_sub(self.base)..r.end.wrapping_sub(self.base)]
    }
}

impl IndexMut<Range<usize>> for PxBuf {
    #[inline]
    fn index_mut(&mut self, r: Range<usize>) -> &mut [Color] {
        let b = self.base;
        &mut self.all_mut()[r.start.wrapping_sub(b)..r.end.wrapping_sub(b)]
    }
}
