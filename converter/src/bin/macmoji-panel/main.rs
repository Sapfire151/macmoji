//! A copy of the Windows emoji panel (Win + .) that also has the emoji Microsoft leaves out.
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
mod catalog;
#[cfg(windows)]
mod keyboard;
#[cfg(all(windows, test))]
mod tests;
#[cfg(windows)]
mod view;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    window::run()
}

#[cfg(not(windows))]
fn main() {}
