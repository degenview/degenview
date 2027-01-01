//! The one declaration of the Core Foundation calls the app makes, behind types that own what they
//! are given: strings, bytes and dictionaries for the Security framework (the Keychain, the
//! process's entitlements), and the release of any object a system call hands over.
//!
//! What reads a value checks its type first, so a value of an unexpected kind is `None`, never
//! memory read as something it is not.

use std::ffi::c_void;
use std::marker::PhantomData;

/// Any Core Foundation object, as the C calls take and return it.
pub(crate) type CFTypeRef = *const c_void;
type CFIndex = isize;
type CFTypeID = usize;

const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[repr(C)]
struct CFDictionaryKeyCallBacks {
    _private: [u8; 0],
}
#[repr(C)]
struct CFDictionaryValueCallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;
    static kCFBooleanTrue: CFTypeRef;

    fn CFRelease(value: CFTypeRef);
    fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFArrayGetTypeID() -> CFTypeID;
    fn CFDataGetTypeID() -> CFTypeID;
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const CFDictionaryKeyCallBacks,
        value_callbacks: *const CFDictionaryValueCallBacks,
    ) -> CFTypeRef;
    fn CFStringCreateWithBytes(
        allocator: CFTypeRef,
        bytes: *const u8,
        length: CFIndex,
        encoding: u32,
        is_external: u8,
    ) -> CFTypeRef;
    fn CFStringGetLength(string: CFTypeRef) -> CFIndex;
    fn CFStringGetBytes(
        string: CFTypeRef,
        range_location: CFIndex,
        range_length: CFIndex,
        encoding: u32,
        loss_byte: u8,
        is_external: u8,
        buffer: *mut u8,
        max_buffer: CFIndex,
        used: *mut CFIndex,
    ) -> CFIndex;
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, length: CFIndex) -> CFTypeRef;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;
}

/// An object that outlives `'a`: a framework's constant, or one an [`Owned`] keeps alive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Borrowed<'a>(CFTypeRef, PhantomData<&'a Owned>);

impl Borrowed<'static> {
    /// A constant a framework exports.
    ///
    /// # Safety
    /// `raw` is a Core Foundation object that is never released, as an exported constant is.
    pub(crate) unsafe fn constant(raw: CFTypeRef) -> Self {
        Self(raw, PhantomData)
    }
}

/// An owned Core Foundation object, released on drop. Never holds NULL.
pub(crate) struct Owned(CFTypeRef);

impl Owned {
    /// Takes over an object a call returned with a reference of its own ("Create" and "Copy"
    /// calls), or `None` if it returned NULL.
    ///
    /// # Safety
    /// `raw` is NULL or a Core Foundation object the caller holds a reference to and gives up here.
    pub(crate) unsafe fn new(raw: CFTypeRef) -> Option<Self> {
        // Lazily: `then_some(Self(raw))` would build — and so drop, and `CFRelease` — a
        // wrapper around NULL whenever a Security call returned nothing, which crashes.
        (!raw.is_null()).then(|| Self(raw))
    }

    /// The object itself, for a call that only looks at it. Good while `self` lives.
    pub(crate) fn as_raw(&self) -> CFTypeRef {
        self.0
    }

    pub(crate) fn borrow(&self) -> Borrowed<'_> {
        Borrowed(self.0, PhantomData)
    }

    /// The text of a string object; `None` for an object of another kind.
    pub(crate) fn text(&self) -> Option<String> {
        // SAFETY: `self` keeps the object alive.
        unsafe { text_of(self.0) }
    }

    /// The strings in an array object, leaving out what is none; `None` for an object of another
    /// kind.
    pub(crate) fn texts(&self) -> Option<Vec<String>> {
        // SAFETY: the type is checked before the array calls; elements are borrowed while the
        // array lives.
        unsafe {
            if CFGetTypeID(self.0) != CFArrayGetTypeID() {
                return None;
            }
            let count = CFArrayGetCount(self.0);
            Some(
                (0..count)
                    .filter_map(|index| text_of(CFArrayGetValueAtIndex(self.0, index)))
                    .collect(),
            )
        }
    }

    /// A copy of the bytes in a data object; `None` for an object of another kind.
    pub(crate) fn bytes(&self) -> Option<Vec<u8>> {
        // SAFETY: the type is checked first; the pointer is valid for `length` bytes while the
        // object lives, and is not followed for none.
        unsafe {
            if CFGetTypeID(self.0) != CFDataGetTypeID() {
                return None;
            }
            let length = CFDataGetLength(self.0).max(0) as usize;
            if length == 0 {
                return Some(Vec::new());
            }
            Some(std::slice::from_raw_parts(CFDataGetBytePtr(self.0), length).to_vec())
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a non-null object this wrapper owns exactly once.
        unsafe { CFRelease(self.0) };
    }
}

/// # Safety
/// `raw` is NULL or a live Core Foundation object.
unsafe fn text_of(raw: CFTypeRef) -> Option<String> {
    // SAFETY: the type is checked first; the buffer is sized for the worst case of four bytes per
    // UTF-16 unit.
    unsafe {
        if raw.is_null() || CFGetTypeID(raw) != CFStringGetTypeID() {
            return None;
        }
        let length = CFStringGetLength(raw);
        let capacity = (length as usize).saturating_mul(4).max(1);
        let mut buffer = vec![0u8; capacity];
        let mut used: CFIndex = 0;
        let converted = CFStringGetBytes(
            raw,
            0,
            length,
            CF_STRING_ENCODING_UTF8,
            0,
            0,
            buffer.as_mut_ptr(),
            capacity as CFIndex,
            &mut used,
        );
        (converted == length).then(|| {
            buffer.truncate(used as usize);
            String::from_utf8_lossy(&buffer).into_owned()
        })
    }
}

/// The constant "true".
pub(crate) fn yes() -> Borrowed<'static> {
    // SAFETY: reading the framework's constant.
    unsafe { Borrowed::constant(kCFBooleanTrue) }
}

pub(crate) fn string(text: &str) -> Option<Owned> {
    // SAFETY: the pointer and length describe `text`, which outlives the call; the result is ours.
    unsafe {
        Owned::new(CFStringCreateWithBytes(
            std::ptr::null(),
            text.as_ptr(),
            text.len() as CFIndex,
            CF_STRING_ENCODING_UTF8,
            0,
        ))
    }
}

pub(crate) fn data(bytes: &[u8]) -> Option<Owned> {
    // SAFETY: the pointer and length describe `bytes`, which outlives the call; the result is ours.
    unsafe {
        Owned::new(CFDataCreate(
            std::ptr::null(),
            bytes.as_ptr(),
            bytes.len() as CFIndex,
        ))
    }
}

/// A dictionary of these keys and values, which it keeps alive itself.
pub(crate) fn dictionary(pairs: &[(Borrowed<'_>, Borrowed<'_>)]) -> Option<Owned> {
    let keys: Vec<CFTypeRef> = pairs.iter().map(|(key, _)| key.0).collect();
    let values: Vec<CFTypeRef> = pairs.iter().map(|(_, value)| value.0).collect();
    // SAFETY: the arrays hold `pairs.len()` valid CF objects; the standard CFType
    // callbacks retain them, so the dictionary owns its own references.
    unsafe {
        Owned::new(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            pairs.len() as CFIndex,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        ))
    }
}

/// How many entries `dictionary` has, and whether each of `pairs` is one of them: the very same
/// key and value, or an equal one. For a test of what a query holds.
#[cfg(test)]
pub(crate) fn dictionary_holds(
    dictionary: &Owned,
    pairs: &[(Borrowed<'_>, Borrowed<'_>)],
) -> (usize, Vec<bool>) {
    unsafe extern "C" {
        fn CFDictionaryGetCount(dictionary: CFTypeRef) -> CFIndex;
        fn CFDictionaryGetValue(dictionary: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFEqual(first: CFTypeRef, second: CFTypeRef) -> u8;
    }
    // SAFETY: `dictionary` came from `dictionary()`; the values it returns are borrowed from it.
    unsafe {
        let held = pairs.iter().map(|(key, value)| {
            let found = CFDictionaryGetValue(dictionary.0, key.0);
            !found.is_null() && CFEqual(found, value.0) != 0
        });
        (
            CFDictionaryGetCount(dictionary.0) as usize,
            held.collect::<Vec<bool>>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_result_is_never_released() {
        // Before the fix this aborted the process with "CFRelease() called with NULL".
        // SAFETY: NULL is allowed.
        assert!(unsafe { Owned::new(std::ptr::null()) }.is_none());
    }

    #[test]
    fn text_and_bytes_come_back_as_they_went_in() {
        for text in ["", "token", "s3cret ünï/😀", "a\0b"] {
            assert_eq!(string(text).unwrap().text().as_deref(), Some(text));
            assert_eq!(
                data(text.as_bytes()).unwrap().bytes().as_deref(),
                Some(text.as_bytes())
            );
        }
    }

    #[test]
    fn an_object_of_another_kind_is_not_read() {
        let (text, bytes) = (string("text").unwrap(), data(b"bytes").unwrap());
        assert_eq!((text.bytes(), text.texts()), (None, None));
        assert_eq!((bytes.text(), bytes.texts()), (None, None));
    }
}
