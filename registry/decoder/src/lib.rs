//! Write one bounded input into an instance, validate it, then drop the instance.
use std::cell::RefCell;

#[path = "../../../src/theme_registry/audio.rs"]
mod audio;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn input_buffer(size: usize) -> *mut u8 {
    if size == 0 || size > 2 * 1024 * 1024 {
        return std::ptr::null_mut();
    }
    INPUT.with_borrow_mut(|buf| {
        buf.resize(size, 0);
        buf.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn validate(format: u32) -> bool {
    let ext = match format {
        1 => "mp3",
        2 => "ogg",
        3 => "flac",
        4 => "wav",
        _ => return false,
    };
    INPUT.with_borrow(|buf| audio::valid_audio(buf, ext))
}
